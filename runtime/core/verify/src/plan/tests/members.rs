//! The rules between a plan that reads an instance and the plan that provides
//! it.

use super::*;

const PAGE: InterfaceId = InterfaceId(2);
const ITEMS: ExportFieldId = ExportFieldId(0);
const INSTANCE: InputId = InputId(2);
const MEMBER: InputId = InputId(3);

type Change = fn(&mut ExecutablePlan);

fn add(plan: &mut ExecutablePlan, ty: TypeDef) -> TypeId {
    plan.types.push(ty);
    TypeId(plan.types.len() as u32 - 1)
}

fn array(plan: &mut ExecutablePlan, element: TypeId) -> TypeId {
    add(plan, TypeDef::Array { element })
}

fn optional(plan: &mut ExecutablePlan, value: TypeId) -> TypeId {
    add(plan, TypeDef::Optional { value })
}

/// Adds an array of records. The plan stores the names of the fields.
fn named(plan: &mut ExecutablePlan, fields: &[(&str, TypeId)]) -> TypeId {
    let rows = unnamed(plan, fields);
    let names = fields.iter().map(|(name, _)| (*name).into()).collect();
    let record = TypeId(rows.0 - 1);
    plan.interface.record_names.insert(record, names);
    rows
}

/// Adds an array of records, as [`named`] does, without the names.
fn unnamed(plan: &mut ExecutablePlan, fields: &[(&str, TypeId)]) -> TypeId {
    let fields = fields.iter().map(|(_, ty)| field(*ty));
    let fields = (0..).zip(fields).collect();
    let record = add(plan, TypeDef::Record { fields });
    array(plan, record)
}

fn name(current: &str) -> ExportName {
    ExportName {
        current: current.into(),
        former: PlanKeys::new(),
    }
}

fn missing(ty: TypeId) -> FieldType {
    FieldType {
        optional: true,
        ..field(ty)
    }
}

/// Adds an output with these columns. A stored relation supplies its rows.
fn provide(plan: &mut ExecutablePlan, output: &str, columns: &[(&str, FieldType)]) -> ViewId {
    let n = plan.views.len() as u32;
    let relation = RelationId(n + 1);
    let columns: Vec<_> = (0..).map(FieldId).zip(columns).collect();
    let fields = columns
        .iter()
        .map(|(id, (_, ty))| (*id, ty.clone()))
        .collect();
    let row_type = add(plan, TypeDef::Row { fields });
    let mut stored = plan.relations[&RELATION].clone();
    let column = stored.fields[&FIELD].clone();
    stored.row_type = row_type;
    stored.fields = columns
        .iter()
        .map(|(id, (_, ty))| {
            let definition = FieldDef {
                ty: ty.clone(),
                default: None,
                ..column.clone()
            };
            (*id, definition)
        })
        .collect();
    plan.relations.insert(relation, stored);
    let inputs = PlanKeys::from([ViewInput::Relation { relation }]);
    plan.queries.insert(
        QueryId(n),
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type,
                operator: Operator::Scan { relation },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type,
            },
            viewer_dependent: false,
            inputs: inputs.clone(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    plan.views.insert(
        ViewId(n),
        ViewDef {
            query: QueryId(n),
            row_type,
            demand: Demand::Maintained,
            inputs,
            kept: None,
            template: None,
            label: LabelExpr::Declared { policy: POLICY },
        },
    );
    plan.interface.outputs.insert(
        ViewId(n),
        ExportOutput {
            name: name(output),
            row_type,
            fields: columns
                .iter()
                .map(|(id, (column, ty))| {
                    let export = ExportField {
                        name: name(column),
                        field: *id,
                        ty: ty.clone(),
                    };
                    (ExportFieldId(id.0), export)
                })
                .collect(),
            label: LabelExpr::Dynamic,
        },
    );
    ViewId(n)
}

fn contract(field: ContractField) -> MinimumInterface {
    MinimumInterface {
        inputs: PlanTable::new(),
        outputs: PlanTable::from([(ITEMS, field)]),
        queries: PlanTable::new(),
        verbs: PlanTable::new(),
        allow_skip: false,
    }
}

fn wants(export: &str, ty: FieldType) -> ContractField {
    ContractField {
        name: name(export),
        ty,
    }
}

#[test]
fn a_wish_checks_an_instance_at_use_and_a_pattern_by_its_exports() {
    let mut reader = fixture();
    let mut home = fixture();
    let contract_ref = |plan: &mut ExecutablePlan, id, outputs: &[&str]| {
        let mut minimum = contract(wants(outputs[0], field(STRING)));
        for (n, output) in outputs.iter().enumerate().skip(1) {
            minimum
                .outputs
                .insert(ExportFieldId(n as u32), wants(output, field(STRING)));
        }
        plan.interface.requires.insert(id, minimum);
        let instance = add(
            plan,
            TypeDef::Reference {
                kind: RefKind::Instance { interface: id },
            },
        );
        let pattern = add(
            plan,
            TypeDef::Reference {
                kind: RefKind::PatternRef { interface: id },
            },
        );
        (optional(plan, instance), pattern)
    };
    let (offer, pattern) = contract_ref(&mut home, PAGE, &["suggestionsStatus", "suggestions"]);
    let (_, suggestions) = contract_ref(&mut reader, InterfaceId(3), &["suggestionsStatus"]);
    let (calendar, other) = contract_ref(&mut reader, InterfaceId(4), &["calendarStatus"]);
    let reader = verify_plan(&reader).unwrap();
    let home = verify_plan(&home).unwrap();

    assert!(reader.accepts_export(suggestions, &home, pattern));
    assert!(!reader.accepts_export(other, &home, pattern));
    assert!(!reader.accepts_export(calendar, &home, offer));
    assert!(reader.accepts_wished_export(calendar, &home, offer));
    assert!(!reader.accepts_wished_export(other, &home, pattern));
    assert!(!reader.accepts_wished_export(calendar, &home, pattern));
    assert!(!reader.accepts_wished_export(calendar, &home, STRING));
}

#[test]
fn a_wish_for_a_record_requires_the_same_fields_and_union_cases() {
    fn record(plan: &mut ExecutablePlan, member: FieldType) -> TypeId {
        add(
            plan,
            TypeDef::Record {
                fields: [(0, member)].into(),
            },
        )
    }

    let mut reader = fixture();
    let mut home = fixture();
    let status = |plan: &mut ExecutablePlan| {
        let cases = [(0, STRING), (1, NUMBER)].into();
        add(plan, TypeDef::Union { cases })
    };
    let requested = status(&mut reader);
    let offered = status(&mut home);
    let cases = [(0, STRING), (1, NUMBER), (2, BOOL)].into();
    let wider = add(&mut home, TypeDef::Union { cases });
    let wanted = record(&mut reader, field(requested));
    let matching = record(&mut home, field(offered));
    let optional = record(&mut home, missing(offered));
    let extra_case = record(&mut home, field(wider));
    let reader = verify_plan(&reader).unwrap();
    let home = verify_plan(&home).unwrap();

    assert!(reader.accepts_wished_export(wanted, &home, matching));
    assert!(!reader.accepts_wished_export(wanted, &home, optional));
    assert!(!reader.accepts_wished_export(wanted, &home, extra_case));
}

#[test]
fn a_pattern_reference_counts_the_search_for_each_required_input() {
    let mut plan = fixture();
    let mut page = contract(wants("title", field(STRING)));
    for id in 0..32 {
        let input = wants(&format!("input{id}"), field(INT));
        page.inputs.insert(ExportFieldId(id), input);
    }
    plan.interface.requires.insert(PAGE, page);
    let mut units = |kind| {
        let ty = add(&mut plan, TypeDef::Reference { kind });
        let budget = schema::Budget::default();
        let result = imports::compatible_unless(
            &mut TypePairs::new(),
            imports::References::Whole,
            &budget,
            (&plan, ty),
            (&plan, ty),
            true,
        );
        assert_eq!(result, Ok(true));
        budget.used()
    };
    let instance = units(RefKind::Instance { interface: PAGE });
    let pattern = units(RefKind::PatternRef { interface: PAGE });
    // Only the pattern checks the inputs in the other direction too.
    assert!(pattern >= instance + schema::scan_work(32 * 32));
}

fn input(ty: TypeId, kind: InputKind) -> InputDef {
    InputDef {
        ty,
        kind,
        default: None,
        requires_integrity: None,
        wish: None,
        scope: None,
    }
}

fn reference() -> InputKind {
    InputKind::Reference {
        reads: PlanKeys::new(),
        writes: PlanKeys::new(),
    }
}

/// How a reader's list matches a provider: whether each row is an element,
/// whether the reader adds the optional wrapper, and the change to the value.
fn resolve(
    reader: &ExecutablePlan,
    ty: TypeId,
    provider: &ExecutablePlan,
) -> Option<(bool, bool, String)> {
    let mut reader = reader.clone();
    let items = wants("items", field(ty));
    reader
        .interface
        .requires
        .insert(PAGE, contract(items.clone()));
    let reader = verify_plan(&reader).unwrap();
    let provider = verify_plan(provider).unwrap();
    let result = reader.array_result(&items, &provider);
    // An optional member never prevents a mount.
    let mounts =
        result.is_some() || matches!(reader.types[ty.0 as usize], TypeDef::Optional { .. });
    assert_eq!(reader.accepts_slot(PAGE, &provider), mounts);
    result.map(|r| (r.sequence, r.wrap, format!("{:?}", r.value)))
}

#[test]
fn a_list_matches_a_column_that_holds_the_array() {
    let mut reader = fixture();
    let list = array(&mut reader, STRING);
    let maybe = optional(&mut reader, list);

    let mut provider = fixture();
    let supplied = array(&mut provider, STRING);
    let wrapped = optional(&mut provider, supplied);
    let numbers = array(&mut provider, NUMBER);

    let found = |wrap, value: &str| Some((false, wrap, value.to_owned()));
    for (column, required, optional) in [
        (
            field(supplied),
            found(false, "Array(Copy)"),
            found(true, "Array(Copy)"),
        ),
        (
            missing(supplied),
            None,
            found(false, "OptionalColumn(Array(Copy))"),
        ),
        (field(wrapped), None, found(false, "Optional(Array(Copy))")),
        (field(numbers), None, None),
        (missing(numbers), None, None),
        (field(STRING), None, None),
    ] {
        let mut provider = provider.clone();
        provide(&mut provider, "items", &[("items", column.clone())]);
        assert_eq!(resolve(&reader, list, &provider), required, "{column:?}");
        assert_eq!(resolve(&reader, maybe, &provider), optional, "{column:?}");
    }
}

#[test]
fn a_case_matches_the_case_with_the_same_tag() {
    fn union(plan: &mut ExecutablePlan, cases: &[TypeId]) -> TypeId {
        add(
            plan,
            TypeDef::Union {
                cases: (0..).zip(cases.iter().copied()).collect(),
            },
        )
    }
    fn items(plan: &mut ExecutablePlan, cases: &[TypeId]) -> TypeId {
        let element = union(plan, cases);
        array(plan, element)
    }
    let mut reader = fixture();
    let nothing = add(&mut reader, TypeDef::Null);
    let title = named(&mut reader, &[("title", STRING)]);
    let count = named(&mut reader, &[("count", NUMBER)]);
    let texts = items(&mut reader, &[nothing, STRING]);
    let records = items(&mut reader, &[nothing, title]);
    let several = items(&mut reader, &[title, count]);

    let mut provider = fixture();
    let nothing = add(&mut provider, TypeDef::Null);
    let title = named(&mut provider, &[("count", NUMBER), ("title", STRING)]);
    let count = named(&mut provider, &[("count", NUMBER)]);
    for (cases, [text, record]) in [
        (vec![nothing, STRING], [true, false]),
        (vec![nothing, title], [false, true]),
        (vec![STRING, nothing], [false, false]),
        (vec![nothing, STRING, NUMBER], [false, false]),
        (vec![title, count], [false, false]),
    ] {
        let mut provider = provider.clone();
        let supplied = items(&mut provider, &cases);
        provide(&mut provider, "items", &[("items", field(supplied))]);
        let found = [texts, records].map(|ty| resolve(&reader, ty, &provider).is_some());
        assert_eq!(found, [text, record], "{cases:?}");
        // Two cases that need names are matched whole, so a field that one of
        // them gained makes them differ.
        assert_eq!(resolve(&reader, several, &provider), None, "{cases:?}");
    }
    let mut same = fixture();
    let title = named(&mut same, &[("title", STRING)]);
    let count = named(&mut same, &[("count", NUMBER)]);
    let supplied = items(&mut same, &[title, count]);
    provide(&mut same, "items", &[("items", field(supplied))]);
    assert!(resolve(&reader, several, &same).is_some());
}

#[test]
fn a_list_matches_the_rows_of_a_sequence() {
    let mut reader = fixture();
    let titles = named(&mut reader, &[("title", STRING)]);
    let maybe = optional(&mut reader, titles);
    let other = named(&mut reader, &[("name", STRING)]);
    let flat = array(&mut reader, STRING);

    let mut provider = fixture();
    let columns = [("count", field(NUMBER)), ("title", field(STRING))];
    let view = provide(&mut provider, "items", &columns);
    assert_eq!(resolve(&reader, titles, &provider), None);
    provider.interface.sequences.insert(view);

    let (sequence, wrap, value) = resolve(&reader, titles, &provider).unwrap();
    assert!(sequence && !wrap, "{value}");
    assert!(value.contains("source: 1, target: 0"), "{value}");
    let (sequence, wrap, _) = resolve(&reader, maybe, &provider).unwrap();
    assert!(sequence && wrap);
    assert_eq!(resolve(&reader, other, &provider), None);
    assert_eq!(resolve(&reader, flat, &provider), None);
}

/// A field that is left out reads like one that holds `undefined`. The column of
/// a row and the field of a record follow one rule.
#[test]
fn a_reader_that_allows_a_missing_value_reads_each_kind_of_field() {
    type Shape = fn(&mut ExecutablePlan) -> FieldType;
    let always: Shape = |_| field(STRING);
    let omitted: Shape = |_| missing(STRING);
    let undefined: Shape = |plan| field(optional(plan, STRING));
    let record = |plan: &mut ExecutablePlan, tag: Shape| {
        let tag = tag(plan);
        let rows = named(plan, &[("tag", tag.ty)]);
        let TypeDef::Record { fields } = &mut plan.types[rows.0 as usize - 1] else {
            unreachable!()
        };
        fields.get_mut(&0).unwrap().optional = tag.optional;
        rows
    };
    for (wanted, supplied, read) in [
        (always, always, Some("Copy")),
        (always, omitted, None),
        (always, undefined, None),
        (omitted, always, Some("Copy")),
        (omitted, omitted, Some("Copy")),
        (omitted, undefined, Some("Copy")),
        (undefined, always, Some("OptionalColumn(Copy)")),
        (undefined, omitted, Some("OptionalColumn(Copy)")),
        (undefined, undefined, Some("Optional(Copy)")),
    ] {
        let mut reader = fixture();
        let rows = record(&mut reader, wanted);

        let mut columns = fixture();
        let tag = supplied(&mut columns);
        let other = ("title", field(STRING));
        let view = provide(&mut columns, "items", &[other, ("tag", tag)]);
        columns.interface.sequences.insert(view);
        let mut whole = fixture();
        let ty = record(&mut whole, supplied);
        provide(&mut whole, "items", &[("items", field(ty))]);

        for provider in [columns, whole] {
            let found = resolve(&reader, rows, &provider).map(|(_, _, value)| value);
            let expected = read.map(|value| format!("value: {value} }}"));
            assert_eq!(found.is_some(), expected.is_some(), "{found:?}");
            if let (Some(found), Some(expected)) = (found, expected) {
                assert!(found.contains(&expected), "{found} without {expected}");
            }
        }
    }
}

#[test]
fn records_match_by_name_unless_a_plan_has_no_names() {
    let mut named_reader = fixture();
    let title = named(&mut named_reader, &[("title", STRING)]);
    let mut old_reader = fixture();
    let positional = unnamed(&mut old_reader, &[("title", STRING)]);
    let maybe = optional(&mut old_reader, positional);
    assert_eq!(title, positional);

    let provider = |add: fn(&mut ExecutablePlan, &[(&str, TypeId)]) -> TypeId,
                    column: &str,
                    ty: fn(TypeId) -> FieldType| {
        let mut plan = fixture();
        let rows = add(&mut plan, &[(column, STRING)]);
        provide(&mut plan, "items", &[("items", ty(rows))]);
        plan
    };
    let copied = Some((false, false, "Copy".to_owned()));
    let other_name = provider(named, "name", field);
    assert!(resolve(&named_reader, title, &provider(named, "title", field)).is_some());
    assert_eq!(resolve(&named_reader, title, &other_name), None);

    assert_eq!(resolve(&old_reader, title, &other_name), copied);
    let old = provider(unnamed, "name", field);
    assert_eq!(resolve(&named_reader, title, &old), copied);
    let old = provider(unnamed, "name", missing);
    assert_eq!(resolve(&old_reader, title, &old), None);
    assert_eq!(
        resolve(&old_reader, maybe, &old),
        Some((false, false, "OptionalColumn(Copy)".to_owned()))
    );
}

#[test]
fn a_list_needs_a_single_output_without_a_caller() {
    let mut reader = fixture();
    let list = array(&mut reader, STRING);
    let mut provider = fixture();
    let supplied = array(&mut provider, STRING);
    let items = [("items", field(supplied))];
    let view = provide(&mut provider, "items", &items);
    assert!(resolve(&reader, list, &provider).is_some());

    let mut method = provider.clone();
    let query = method.queries.get_mut(&QueryId(view.0)).unwrap();
    query.parameters.push(Parameter {
        id: ParameterId(0),
        ty: STRING,
        source: ParameterSource::Caller,
    });
    assert_eq!(resolve(&reader, list, &method), None);

    let renamed = provide(&mut provider, "rows", &items);
    let output = provider.interface.outputs.get_mut(&renamed).unwrap();
    output.name.former.insert("items".into());
    assert_eq!(resolve(&reader, list, &provider), None);
}

#[test]
fn only_an_unchanged_value_is_a_direct_copy() {
    let copy = || Box::new(Translation::Copy);
    assert!(Translation::Array(copy()).direct());
    let union = |case| Translation::Union([(0, Translation::Copy), (1, case)].into());
    assert!(union(Translation::Copy).direct());
    assert!(!union(Translation::Record(vec![])).direct());
    for changed in [
        Translation::Optional(copy()),
        Translation::OptionalColumn(copy()),
        Translation::Record(vec![]),
    ] {
        assert!(!changed.direct());
        assert!(!Translation::Array(Box::new(changed)).direct());
    }
}

#[test]
fn a_scalar_is_not_read_from_a_sequence() {
    let mut reader = fixture();
    let title = wants("title", field(STRING));
    reader.interface.requires.insert(PAGE, contract(title));
    let mut provider = fixture();
    let view = provide(&mut provider, "title", &[("title", field(STRING))]);
    let accepts = |provider: &ExecutablePlan| {
        let reader = verify_plan(&reader).unwrap();
        reader.accepts_slot(PAGE, &verify_plan(provider).unwrap())
    };
    assert!(accepts(&provider));
    provider.interface.sequences.insert(view);
    assert!(!accepts(&provider));
}

/// A plan that passes on the exports of the instance in its input.
fn wrapper(field: ContractField, plan: &mut ExecutablePlan) {
    plan.interface.requires.insert(PAGE, contract(field));
    let kind = RefKind::Instance { interface: PAGE };
    let ty = add(plan, TypeDef::Reference { kind });
    plan.inputs.insert(INSTANCE, input(ty, reference()));
    plan.interface.delegate = Some(INSTANCE);
}

#[test]
fn a_wrapper_passes_on_the_lists_that_its_own_input_requires() {
    type Rows = fn(&mut ExecutablePlan, &[(&str, TypeId)]) -> TypeId;
    let accepts = |reads: Rows, passes: Rows, name: &str, ty: fn(TypeId) -> FieldType| {
        let mut reader = fixture();
        let rows = reads(&mut reader, &[("title", STRING)]);
        let items = wants("items", field(rows));
        reader.interface.requires.insert(PAGE, contract(items));
        let mut plan = fixture();
        let rows = passes(&mut plan, &[(name, STRING)]);
        wrapper(wants("items", ty(rows)), &mut plan);
        let reader = verify_plan(&reader).unwrap();
        reader.accepts_mount(PAGE, &verify_plan(&plan).unwrap())
    };
    assert!(accepts(named, named, "title", field));
    assert!(!accepts(named, named, "name", field));
    assert!(!accepts(named, named, "title", missing));
    assert!(accepts(named, unnamed, "name", field));
    assert!(accepts(unnamed, named, "name", field));
}

/// A plan with a function that reads a window of `items`. Its constants 3 to 5
/// are the count, the column to search and an unused number.
fn window(searches: bool) -> (ExecutablePlan, FunctionId) {
    let mut plan = fixture();
    let rows = unnamed(&mut plan, &[("title", STRING), ("count", INT)]);
    let items = wants("items", field(rows));
    plan.interface.requires.insert(PAGE, contract(items));
    let kind = RefKind::Instance { interface: PAGE };
    let instance = add(&mut plan, TypeDef::Reference { kind });
    let int = |value| Constant::Value {
        ty: INT,
        value: Literal::Int { value },
    };
    plan.constants.extend([int(4096), int(0)]);
    let parameters = vec![instance, STRING, INT];
    let signature = add(
        &mut plan,
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: rows,
        },
    );
    let constant = |n| {
        let constant = ConstantId(n);
        instruction(Some(INT), Operation::Constant { constant })
    };
    let mut read = function(signature, parameters, FunctionKind::Pure);
    let mut arguments = vec![ValueId(0), ValueId(3)];
    if searches {
        arguments.extend([ValueId(4), ValueId(1)]);
    }
    let op = LibraryOpId::member(LibraryOpId::MEMBER_WINDOW, instance, ITEMS).unwrap();
    read.body.instructions = vec![
        constant(3),
        constant(4),
        instruction(
            Some(rows),
            Operation::Library {
                op,
                arguments,
                regex: None,
            },
        ),
    ];
    read.body.exit = Exit::Return {
        value: Some(ValueId(5)),
    };
    plan.functions.push(read);
    let id = FunctionId(plan.functions.len() as u32 - 1);
    (plan, id)
}

fn arguments(plan: &mut ExecutablePlan) -> &mut Vec<ValueId> {
    let read = plan.functions.last_mut().unwrap();
    let Operation::Library { arguments, .. } = &mut read.body.instructions[2].operation else {
        unreachable!()
    };
    arguments
}

fn items(plan: &mut ExecutablePlan) -> &mut FieldType {
    let page = plan.interface.requires.get_mut(&PAGE).unwrap();
    &mut page.outputs.get_mut(&ITEMS).unwrap().ty
}

fn record(plan: &mut ExecutablePlan) -> &mut PlanTable<u32, FieldType> {
    let fields = plan.types.iter_mut().find_map(|ty| match ty {
        TypeDef::Record { fields } => Some(fields),
        _ => None,
    });
    fields.unwrap()
}

#[test]
fn a_window_reads_a_bounded_part_of_a_required_list() {
    let refused: [(PlanRejection, Change); 13] = [
        (InvalidBinding, |plan| {
            let page = plan.interface.requires.remove(&PAGE).unwrap();
            plan.interface.provides.insert(PAGE, page);
        }),
        (InvalidBinding, |plan| {
            let page = plan.interface.requires.get_mut(&PAGE).unwrap();
            page.outputs = PlanTable::new();
        }),
        (InvalidBinding, |plan| items(plan).ty = STRING),
        (InvalidBinding, |plan| items(plan).optional = true),
        (InvalidBinding, |plan| {
            items(plan).requires_integrity = Some(POLICY);
        }),
        (OperandType, |plan| arguments(plan).truncate(1)),
        // Only a constant can bound the window.
        (OperandType, |plan| arguments(plan)[1] = ValueId(2)),
        (OperandType, |plan| arguments(plan)[1] = ValueId(1)),
        (OperandType, |plan| {
            plan.constants[3] = Constant::Value {
                ty: INT,
                value: Literal::Int { value: 4097 },
            };
        }),
        (OperandType, |plan| {
            plan.constants[3] = Constant::Value {
                ty: INT,
                value: Literal::Int { value: -1 },
            };
        }),
        (OperandType, |plan| arguments(plan).push(ValueId(4))),
        (OperandType, |plan| {
            arguments(plan).extend([ValueId(4); 2]);
            arguments(plan).push(ValueId(1));
        }),
        (ResultType, |plan| {
            let read = plan.functions.last_mut().unwrap();
            read.body.instructions[2].result = Some(STRING);
        }),
    ];
    for searches in [false, true] {
        let (plan, _) = window(searches);
        for (reason, change) in &refused {
            mutation(&plan, *reason, change);
        }
    }

    let (mut plan, id) = window(false);
    plan.functions[id.0 as usize].kind = FunctionKind::Handler;
    assert_eq!(verify_plan(&plan).unwrap_err(), InvalidBinding);
}

#[test]
fn a_window_searches_one_text_column() {
    let (plan, _) = window(true);
    let refused: [Change; 9] = [
        // Only a constant can select the column.
        |plan| arguments(plan)[2] = ValueId(2),
        |plan| arguments(plan)[2] = ValueId(1),
        |plan| arguments(plan)[3] = ValueId(2),
        |plan| record(plan).get_mut(&0).unwrap().optional = true,
        |plan| record(plan).get_mut(&0).unwrap().ty = INT,
        |plan| {
            record(plan).get_mut(&0).unwrap().requires_integrity = Some(POLICY);
        },
        // The list has a column 1, which holds a number, and no column 2.
        |plan| {
            plan.constants[4] = Constant::Value {
                ty: INT,
                value: Literal::Int { value: 1 },
            };
        },
        |plan| {
            plan.constants[4] = Constant::Value {
                ty: INT,
                value: Literal::Int { value: 2 },
            };
        },
        |plan| {
            let rows = items(plan).ty;
            plan.types[rows.0 as usize] = TypeDef::Array { element: STRING };
        },
    ];
    for change in refused {
        mutation(&plan, OperandType, change);
    }
}

/// A plan in which an export of one input supplies another input.
fn member_input(is_optional: bool) -> ExecutablePlan {
    let mut plan = fixture();
    let rows = array(&mut plan, STRING);
    let export = if is_optional {
        missing(rows)
    } else {
        field(rows)
    };
    let ty = if is_optional {
        optional(&mut plan, rows)
    } else {
        rows
    };
    let page = contract(wants("items", export));
    plan.interface.requires.insert(PAGE, page);
    let kind = RefKind::Instance { interface: PAGE };
    let instance = add(&mut plan, TypeDef::Reference { kind });
    plan.inputs.insert(INSTANCE, input(instance, reference()));
    plan.inputs.insert(MEMBER, input(ty, InputKind::Value));
    let member = MemberInput {
        instance: INSTANCE,
        export: ITEMS,
    };
    plan.interface.member_inputs.insert(MEMBER, member);
    plan
}

#[test]
fn a_member_input_has_the_type_of_its_export() {
    let refused: [(PlanRejection, Change); 9] = [
        (UnknownInput(InputId(9)), |plan| {
            let inputs = &mut plan.interface.member_inputs;
            inputs.get_mut(&MEMBER).unwrap().instance = InputId(9);
        }),
        (InvalidReferenceKind, |plan| {
            let inputs = &mut plan.interface.member_inputs;
            inputs.get_mut(&MEMBER).unwrap().instance = InputId(0);
        }),
        (UnknownInterface(PAGE), |plan| {
            let page = plan.interface.requires.remove(&PAGE).unwrap();
            plan.interface.provides.insert(PAGE, page);
        }),
        (InvalidBinding, |plan| {
            let inputs = &mut plan.interface.member_inputs;
            inputs.get_mut(&MEMBER).unwrap().export = ExportFieldId(9);
        }),
        (InvalidBinding, |plan| {
            plan.inputs.get_mut(&MEMBER).unwrap().ty = STRING;
        }),
        (InvalidBinding, |plan| {
            let export = items(plan);
            export.optional = !export.optional;
        }),
        (InvalidBinding, |plan| {
            items(plan).requires_integrity = Some(POLICY);
        }),
        (InvalidBinding, |plan| {
            plan.inputs.get_mut(&MEMBER).unwrap().requires_integrity = Some(POLICY);
        }),
        (InvalidBinding, |plan| {
            plan.inputs.get_mut(&MEMBER).unwrap().wish = Some(WishSpec {
                source: WishSource::Space,
                name: "page".into(),
            });
        }),
    ];
    for is_optional in [false, true] {
        let plan = member_input(is_optional);
        for (reason, change) in &refused {
            mutation(&plan, *reason, change);
        }
    }
}

#[test]
fn an_instance_that_can_be_absent_supplies_an_optional_input() {
    for is_optional in [false, true] {
        let mut plan = member_input(is_optional);
        let instance = plan.inputs[&INSTANCE].ty;
        let instance = optional(&mut plan, instance);
        plan.inputs
            .insert(INSTANCE, input(instance, InputKind::Value));
        let list = items(&mut plan).ty;
        let absent = optional(&mut plan, list);
        plan.inputs.get_mut(&MEMBER).unwrap().ty = absent;
        verify_plan(&plan).unwrap();
        mutation(&plan, InvalidBinding, |plan| {
            plan.inputs.get_mut(&MEMBER).unwrap().ty = items(plan).ty;
        });
        mutation(&plan, InvalidBinding, |plan| {
            items(plan).ty = STRING;
            let ty = optional(plan, STRING);
            plan.inputs.get_mut(&MEMBER).unwrap().ty = ty;
        });
        // An export whose own type is optional is not made optional twice.
        if !is_optional {
            items(&mut plan).ty = absent;
            verify_plan(&plan).unwrap();
            mutation(&plan, InvalidBinding, |plan| {
                let ty = optional(plan, STRING);
                items(plan).ty = ty;
                plan.inputs.get_mut(&MEMBER).unwrap().ty = ty;
            });
            mutation(&plan, InvalidBinding, |plan| {
                plan.inputs.get_mut(&MEMBER).unwrap().ty = list;
            });
        }
    }
}

/// A plan with a query over the rows of an optional array input.
fn optional_rows() -> ExecutablePlan {
    let mut plan = query_fixture();
    let rows = array(&mut plan, ROW);
    let ty = optional(&mut plan, rows);
    plan.inputs.insert(MEMBER, input(ty, InputKind::Value));
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes[0].operator = Operator::Input {
        input: MEMBER,
        arguments: PlanTable::new(),
    };
    query.evaluation = Evaluation::Recompute;
    query.inputs.insert(ViewInput::Binding { input: MEMBER });
    plan.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    plan
}

#[test]
fn a_query_reads_the_rows_of_an_optional_array() {
    let refused: [(PlanRejection, Change); 3] = [
        (QueryOperatorType, |plan| {
            let ty = optional(plan, STRING);
            plan.inputs.get_mut(&MEMBER).unwrap().ty = ty;
        }),
        (QueryOperatorType, |plan| {
            let strings = array(plan, STRING);
            let ty = optional(plan, strings);
            plan.inputs.get_mut(&MEMBER).unwrap().ty = ty;
        }),
        (InvalidParameter, |plan| {
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.nodes[0].operator = Operator::Input {
                input: MEMBER,
                arguments: PlanTable::from([(
                    ParameterId(0),
                    QueryArgument::Constant { id: ConstantId(0) },
                )]),
            };
        }),
    ];
    for (reason, change) in refused {
        mutation(&optional_rows(), reason, change);
    }
}

/// Adds a reference to an instance with this many outputs. Each name ends with
/// `suffix`.
fn instance(plan: &mut ExecutablePlan, interface: u32, outputs: u32, suffix: &str) -> TypeId {
    let interface = InterfaceId(interface);
    let mut minimum = contract(wants("items", field(STRING)));
    for id in 1..outputs {
        let output = wants(&format!("m{id}{suffix}"), field(STRING));
        minimum.outputs.insert(ExportFieldId(id), output);
    }
    plan.interface.requires.insert(interface, minimum);
    let kind = RefKind::Instance { interface };
    add(plan, TypeDef::Reference { kind })
}

/// Adds a record of these named fields.
fn holder(plan: &mut ExecutablePlan, fields: &[(&str, TypeId)]) -> TypeId {
    TypeId(named(plan, fields).0 - 1)
}

#[test]
fn a_reference_in_many_places_of_a_record_is_compared_once() {
    let mut plan = fixture();
    let mut ty = instance(&mut plan, PAGE.0, 400, "");
    for _ in 0..13 {
        ty = holder(&mut plan, &[("a", ty), ("b", ty)]);
    }
    let plan = verify_plan(&plan).unwrap();
    assert!(plan.reads_type(ty, &plan, ty));
}

#[test]
fn one_budget_covers_all_references_of_a_record() {
    // The cost of a name grows with its length.
    let long = "x".repeat(3_200);
    let reads = |references: u32| {
        let mut plan = fixture();
        let names: Vec<_> = (0..references).map(|n| format!("r{n}")).collect();
        let fields: Vec<_> = (PAGE.0..)
            .zip(&names)
            .map(|(id, name)| (name.as_str(), instance(&mut plan, id, 100, &long)))
            .collect();
        let ty = holder(&mut plan, &fields);
        let plan = verify_plan(&plan).unwrap();
        // Copying the record whole has the same limit.
        let copies = plan.accepts_export(ty, &plan, ty);
        assert_eq!(plan.reads_type(ty, &plan, ty), copies);
        copies
    };
    assert!(reads(2));
    assert!(!reads(20));
}

#[test]
fn a_wrapper_does_not_pass_on_a_method_that_takes_an_instance() {
    let mounts = |takes_instance: bool| {
        let mut plan = fixture();
        let mut ty = STRING;
        if takes_instance {
            let page = instance(&mut plan, PAGE.0 + 1, 1, "");
            ty = holder(&mut plan, &[("page", page)]);
        }
        let parameter = Parameter {
            id: ParameterId(0),
            ty,
            source: ParameterSource::Caller,
        };
        let method = ContractQuery {
            name: name("find"),
            parameters: vec![parameter],
            row_type: STRING,
        };
        let mut wrapping = plan.clone();
        wrapper(wants("items", field(STRING)), &mut wrapping);
        let minimum = plan
            .interface
            .requires
            .entry(PAGE)
            .or_insert_with(|| contract(wants("items", field(STRING))));
        minimum.queries.insert(ExportQueryId(0), method.clone());
        let minimum = wrapping.interface.requires.get_mut(&PAGE).unwrap();
        minimum.queries.insert(ExportQueryId(0), method);
        let reader = verify_plan(&plan).unwrap();
        reader.accepts_mount(PAGE, &verify_plan(&wrapping).unwrap())
    };
    assert!(mounts(false));
    assert!(!mounts(true));
}

/// A reader can keep the evidence for a whole value only where it gets the
/// provider's value itself.
#[test]
fn a_translation_tells_a_copy_from_a_value_with_selected_fields() {
    let copy = || Box::new(Translation::Copy);
    let record = || Box::new(Translation::Record(vec![]));
    let union = |second: Box<Translation>| {
        Translation::Union(PlanTable::from([(0, *copy()), (1, *second)]))
    };
    for (translation, direct, selects_fields) in [
        (Translation::Copy, true, false),
        (*record(), false, true),
        (Translation::Array(copy()), true, false),
        (Translation::Array(record()), false, true),
        (Translation::Map(copy()), false, false),
        (Translation::Map(record()), false, true),
        (Translation::Optional(copy()), false, false),
        (Translation::Optional(record()), false, true),
        (Translation::OptionalColumn(copy()), false, false),
        (Translation::OptionalColumn(record()), false, true),
        (union(copy()), true, false),
        (union(record()), false, true),
    ] {
        assert_eq!(translation.direct(), direct, "{translation:?}");
        assert_eq!(
            translation.selects_fields(),
            selects_fields,
            "{translation:?}"
        );
    }
}

/// The relation that [`lines`] adds.
const LINES: RelationId = RelationId(1);

/// Adds a relation of lines and a type for a list of references to them. A line
/// has a text, a number and an optional note.
fn lines(plan: &mut ExecutablePlan) -> TypeId {
    // Two plans without the names of any record are compared by position.
    named(plan, &[("title", STRING)]);
    let view = provide(plan, "stored", &line_columns());
    let row_type = plan.views[&view].row_type;
    let kind = RefKind::RowRef { row_type };
    let line = add(plan, TypeDef::Reference { kind });
    array(plan, line)
}

/// A function that copies fields of its argument into a record. A row is
/// resolved first. Each entry is the source of the next column.
fn copy(row: Option<RelationId>, columns: &[u32]) -> Function {
    let mut map = function(NO_ARGS, vec![ROW], FunctionKind::Pure);
    let mut from = ValueId(0);
    let reads = &mut map.body.instructions;
    if let Some(relation) = row {
        let resolve = Operation::RowResolve {
            relation,
            row: from,
        };
        reads.push(instruction(Some(ROW), resolve));
        from = ValueId(1);
    }
    let first = reads.len() as u32 + 1;
    reads.extend(columns.iter().map(|&column| {
        let read = match row {
            Some(_) => Operation::RowGet {
                row: from,
                field: FieldId(column),
            },
            None => Operation::RecordGet {
                record: from,
                field: column,
            },
        };
        instruction(Some(STRING), read)
    }));
    let fields = (0..columns.len() as u32)
        .map(|field| RecordEntry {
            field,
            value: ValueId(first + field),
        })
        .collect();
    let record = Operation::RecordNew { fields };
    reads.push(instruction(Some(ROW), record));
    let value = Some(ValueId(reads.len() as u32));
    map.body.exit = Exit::Return { value };
    map
}

/// Adds a sequence `items` with these columns. The nodes follow a scan of the
/// lines, each on the node before it. Only the comparison reads this plan.
fn items_of(
    plan: &mut ExecutablePlan,
    nodes: impl IntoIterator<Item = Operator>,
    columns: &[(&str, FieldType)],
) {
    let view = provide(plan, "items", columns);
    plan.interface.sequences.insert(view);
    let row_type = plan.views[&view].row_type;
    let query = plan.queries.get_mut(&QueryId(view.0)).unwrap();
    query.nodes[0].operator = Operator::Scan { relation: LINES };
    let nodes = nodes.into_iter();
    query
        .nodes
        .extend(nodes.map(|operator| QueryNode { row_type, operator }));
    query.output.node = NodeId(query.nodes.len() as u32 - 1);
}

fn edge(node: u32) -> QueryEdge {
    QueryEdge {
        node: NodeId(node),
        row_type: ROW,
    }
}

fn mapped(plan: &mut ExecutablePlan, from: u32, map: Function) -> Operator {
    plan.functions.push(map);
    Operator::Map {
        from: edge(from),
        function: FunctionId(plan.functions.len() as u32 - 1),
        sub_key: None,
    }
}

fn schema(plan: &ExecutablePlan) -> PlanSchema<'_> {
    PlanSchema {
        plan,
        hash: PlanHash([0; 32]),
    }
}

/// How a reader that wants references gets `items`.
fn reads_lines(
    reader: &ExecutablePlan,
    list: TypeId,
    provider: &ExecutablePlan,
) -> Option<MemberResult> {
    let items = wants("items", field(list));
    let (reader, provider) = (schema(reader), schema(provider));
    let found = reader.array_result(&items, &provider);
    assert_eq!(reader.gives_field(&items, &provider), found.is_some());
    found
}

/// The columns that [`copy`] gives for the three fields of a line.
fn line_columns() -> [(&'static str, FieldType); 3] {
    [
        ("text", field(STRING)),
        ("rank", field(NUMBER)),
        ("note", missing(STRING)),
    ]
}

#[test]
fn a_list_of_references_matches_one_of_the_same_relation() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    let own = lines(&mut provider);
    let other = provide(&mut provider, "other", &line_columns());
    let row_type = provider.views[&other].row_type;
    let kind = RefKind::RowRef { row_type };
    let other = add(&mut provider, TypeDef::Reference { kind });
    let other = array(&mut provider, other);
    let kind = RefKind::RowRef { row_type: STRING };
    let nothing = add(&mut provider, TypeDef::Reference { kind });
    let nothing = array(&mut provider, nothing);
    for (supplied, found) in [(own, true), (other, false), (nothing, false)] {
        let mut provider = provider.clone();
        provide(&mut provider, "items", &[("items", field(supplied))]);
        let result = reads_lines(&reader, list, &provider);
        assert_eq!(result.is_some(), found, "{supplied:?}");
        assert!(result.is_none_or(|shape| shape.value.direct()));

        // The numbers mean something else in another lineage.
        provider.header.lineage = LineageId([1; 32]);
        assert!(reads_lines(&reader, list, &provider).is_none());
    }
}

/// A list that is sorted, cut or filtered comes with the fields of its rows, and
/// not with references.
#[test]
fn records_of_whole_rows_match_references_to_the_rows() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    lines(&mut provider);
    let whole = || copy(Some(LINES), &[0, 1, 2]);
    let filter = Operator::Filter {
        from: edge(0),
        predicate: FunctionId(2),
    };
    let first = |filter| Operator::Project {
        from: edge(0),
        sources: vec![],
        arguments: vec![],
        function: FunctionId(2),
        filter,
        first: false,
    };
    let cut = Operator::Window {
        from: edge(0),
        spec: Window {
            order: vec![],
            anchor: WindowAnchor::Start,
            direction: Direction::Ascending,
            offset: None,
            count: QueryArgument::Constant { id: ConstantId(0) },
        },
    };
    let ahead = Operator::Filter {
        from: edge(1),
        predicate: FunctionId(2),
    };
    for (before, found) in [
        (filter, true),
        (first(true), true),
        (cut, true),
        // A projection can make other rows, and an edge names an earlier node.
        (first(false), false),
        (ahead, false),
    ] {
        let mut provider = provider.clone();
        let map = mapped(&mut provider, 1, whole());
        items_of(&mut provider, [before.clone(), map], &line_columns());
        let result = reads_lines(&reader, list, &provider);
        assert_eq!(result.is_some(), found, "{before:?}");
        let Some(shape) = result else { continue };
        assert!(shape.sequence && !shape.value.direct());
        assert!([0, 1, 2].iter().all(|&n| shape.selects(FieldId(n))));
        assert!(!shape.selects(FieldId(3)));
        let Translation::Row(row) = shape.value else {
            panic!("{:?}", shape.value)
        };
        assert_eq!(row.relation, LINES);
        let columns = row.columns.iter();
        let columns: Vec<_> = columns.map(|c| (c.source, c.target, c.optional)).collect();
        assert_eq!(columns, [(0, 0, false), (1, 1, false), (2, 2, true)]);
    }

    // A record without a map is the row itself, which a reader gets otherwise.
    items_of(&mut provider, [], &line_columns());
    assert!(reads_lines(&reader, list, &provider).is_none());
}

/// Each map can put a field into another column. The reader finds it there.
#[test]
fn a_field_is_followed_through_several_maps() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    lines(&mut provider);
    let [text, rank, note] = line_columns();
    let [text, rank, note] = [text.1, rank.1, note.1];
    let columns = [("rank", rank), ("note", note), ("text", text)];
    for (second, found) in [
        // The first gives note, text, rank, and the second rank, note, text.
        (copy(None, &[2, 0, 1]), true),
        // There is no such column.
        (copy(None, &[2, 0, 7]), false),
        // The second map gets a record, and not a row.
        (copy(Some(LINES), &[2, 0, 1]), false),
    ] {
        let mut provider = provider.clone();
        let first = mapped(&mut provider, 0, copy(Some(LINES), &[2, 0, 1]));
        let second = mapped(&mut provider, 1, second);
        items_of(&mut provider, [first, second], &columns);
        let result = reads_lines(&reader, list, &provider);
        assert_eq!(result.is_some(), found);
        let Some(Translation::Row(row)) = result.map(|shape| shape.value) else {
            continue;
        };
        let columns = row.columns.iter();
        let columns: Vec<_> = columns.map(|c| (c.source, c.target)).collect();
        assert_eq!(columns, [(2, 0), (0, 1), (1, 2)]);
    }
}

/// The reader gets a reference to the stored row, so each field that it can read
/// has to be the stored one.
#[test]
fn a_record_that_changes_a_line_does_not_match_a_reference() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    lines(&mut provider);
    let whole = || copy(Some(LINES), &[0, 1, 2]);
    let changed: [fn(&mut Function); 7] = [
        |map| map.body.parameters.push(ROW),
        |map| map.body.instructions.clear(),
        |map| map.body.instructions[1].result = None,
        |map| {
            let constant = ConstantId(0);
            map.body.instructions[1].operation = Operation::Constant { constant };
        },
        |map| {
            let row = ValueId(0);
            let relation = RelationId(0);
            map.body.instructions[0].operation = Operation::RowResolve { relation, row };
        },
        |map| {
            map.body.instructions.pop();
        },
        |map| map.body.exit = Exit::Return { value: None },
    ];
    for (n, change) in changed.into_iter().enumerate() {
        let mut provider = provider.clone();
        let mut map = whole();
        change(&mut map);
        let map = mapped(&mut provider, 0, map);
        items_of(&mut provider, [map], &line_columns());
        assert!(reads_lines(&reader, list, &provider).is_none(), "{n}");
    }

    // A record can hold the row or its argument, which are no fields of it.
    let mut map = whole();
    let Operation::RecordNew { fields } = &mut map.body.instructions[4].operation else {
        panic!("{map:?}")
    };
    fields[0].value = ValueId(1);
    let map = mapped(&mut provider, 0, map);
    items_of(&mut provider, [map], &line_columns());
    assert!(reads_lines(&reader, list, &provider).is_none());
}

#[test]
fn only_a_shared_stored_relation_gives_its_rows() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    lines(&mut provider);
    let map = mapped(&mut provider, 0, copy(Some(LINES), &[0, 1, 2]));
    items_of(&mut provider, [map], &line_columns());
    assert!(reads_lines(&reader, list, &provider).is_some());
    let changed: [Change; 4] = [
        |plan| plan.relations.get_mut(&LINES).unwrap().scope = Scope::PerUser,
        |plan| {
            plan.relations.get_mut(&LINES).unwrap().source = RelationSource::Occurrences {
                member: FieldId(0),
                order: FieldId(1),
            };
        },
        |plan| {
            plan.relations.remove(&LINES);
        },
        |plan| plan.header.lineage = LineageId([1; 32]),
    ];
    for (n, change) in changed.into_iter().enumerate() {
        let mut provider = provider.clone();
        change(&mut provider);
        assert!(reads_lines(&reader, list, &provider).is_none(), "{n}");
    }

    // The rows of another relation are not lines, even with the same fields.
    let other = provide(&mut provider, "other", &line_columns());
    let relation = RelationId(other.0 + 1);
    let map = mapped(&mut provider, 0, copy(Some(relation), &[0, 1, 2]));
    let view = provider.interface.sequences.iter().next().copied().unwrap();
    let query = provider.queries.get_mut(&QueryId(view.0)).unwrap();
    query.nodes[0].operator = Operator::Scan { relation };
    query.nodes[1].operator = map;
    assert!(reads_lines(&reader, list, &provider).is_none());
}

/// Two versions of a pattern can differ in the fields of a line.
#[test]
fn a_reader_needs_each_field_that_its_line_requires() {
    let mut reader = fixture();
    let list = lines(&mut reader);
    let mut provider = fixture();
    lines(&mut provider);
    let maybe = optional(&mut provider, STRING);
    let [text, rank, note] = line_columns();
    let found = |copied: &[u32], columns: &[(&str, FieldType)]| {
        let mut provider = provider.clone();
        let map = mapped(&mut provider, 0, copy(Some(LINES), copied));
        items_of(&mut provider, [map], columns);
        let shape = reads_lines(&reader, list, &provider)?;
        let Translation::Row(row) = shape.value else {
            panic!("{:?}", shape.value)
        };
        Some(row.columns.len())
    };
    let all = [text.clone(), rank.clone(), note];
    assert_eq!(found(&[0, 1, 2], &all), Some(3));
    // The note can be absent. The rank cannot.
    assert_eq!(found(&[0, 1], &[text.clone(), rank.clone()]), Some(2));
    assert_eq!(found(&[0], std::slice::from_ref(&text)), None);
    let optional_rank = ("rank", missing(NUMBER));
    assert_eq!(found(&[0, 1], &[text.clone(), optional_rank]), None);
    assert_eq!(
        found(&[0, 1], &[text.clone(), ("rank", field(STRING))]),
        None
    );
    // The output leaves out a column that the record has.
    assert_eq!(found(&[0, 1], std::slice::from_ref(&text)), None);
    // A list that is cut gives an optional field as an optional value.
    let cut = [text.clone(), rank.clone(), ("note", field(maybe))];
    assert_eq!(found(&[0, 1, 2], &cut), Some(3));
    let required = [text, ("rank", field(maybe))];
    assert_eq!(found(&[0, 1], &required), None);
}

#[test]
fn a_window_cannot_supply_rows_inside_a_nullable_value() {
    fn nullable_lines(plan: &mut ExecutablePlan) -> TypeId {
        let list = lines(plan);
        let TypeDef::Array { element } = plan.types[list.0 as usize] else {
            unreachable!()
        };
        let nothing = add(plan, TypeDef::Null);
        let cases = PlanTable::from([(0, nothing), (1, element)]);
        let nullable = add(plan, TypeDef::Union { cases });
        array(plan, nullable)
    }
    let mut reader = fixture();
    let list = nullable_lines(&mut reader);
    let mut provider = fixture();
    let own = nullable_lines(&mut provider);
    provide(&mut provider, "items", &[("items", field(own))]);
    assert!(
        reads_lines(&reader, list, &provider)
            .unwrap()
            .value
            .direct()
    );
    let items = wants("items", field(list));
    assert!(!schema(&reader).can_read_window(&items, &schema(&provider)));
}
