//! Checks which searches the store may answer from a posting index. The
//! functions here have the form that the compiler gives them.

use super::*;

const TEXT: TypeId = TypeId(0);
const SEARCHED: TypeId = TypeId(1);
const INDEX: SearchIndexId = SearchIndexId(0);
const UNIT: ConstantId = ConstantId(0);
const ZERO: ConstantId = ConstantId(1);
const ONE: ConstantId = ConstantId(2);
const COLUMNS: FunctionId = FunctionId(0);
const SEARCH: FunctionId = FunctionId(1);

fn step(operation: Operation) -> Instruction {
    Instruction {
        result: Some(TEXT),
        operation,
    }
}

fn constant(constant: ConstantId) -> Instruction {
    step(Operation::Constant { constant })
}

fn slots(end: u32) -> Vec<ValueId> {
    (0..end).map(ValueId).collect()
}

fn block(instructions: Vec<Instruction>, exit: Exit) -> Block {
    Block {
        parameters: vec![],
        result: None,
        instructions,
        exit,
    }
}

fn arm(end: u32, instructions: Vec<Instruction>, exit: Exit) -> Box<Arm> {
    Box::new(Arm {
        arguments: slots(end),
        body: block(instructions, exit),
    })
}

/// Stores the latest of `end` slots in `local`.
fn set(local: LocalId, end: u32) -> Instruction {
    let steps = vec![
        constant(UNIT),
        step(Operation::LocalSet {
            local,
            value: ValueId(end - 1),
        }),
    ];
    let exit = Exit::Yield {
        value: Some(ValueId(end)),
    };
    step(Operation::Block {
        arm: arm(end, steps, exit),
    })
}

/// Maps the array in slot `source` into a new array in slot `n`. Each item is
/// in slot `n + 6`, and `projection` starts at slot `n + 10`.
fn mapping(n: u32, source: u32, local: LocalId, projection: Vec<Instruction>) -> Vec<Instruction> {
    let source = ValueId(source);
    let index = n + 4;
    let entry = index + 2;
    let branch = |depth, kind, arguments| Exit::Branch {
        target: Branch {
            depth,
            kind,
            arguments,
        },
    };
    let mut steps = vec![
        step(Operation::ArrayGet {
            array: source,
            index: ValueId(index),
            out_of_range: OutOfRange::Fault,
        }),
        constant(ONE),
        step(Operation::IntArithmetic {
            op: Arithmetic::Add,
            left: ValueId(index),
            right: ValueId(entry + 1),
        }),
        set(local, entry + 3),
    ];
    steps.extend(projection);
    let pushed = entry + steps.len() as u32;
    steps.push(step(Operation::ArrayPush {
        array: ValueId(n),
        value: ValueId(pushed - 1),
    }));
    steps.push(constant(UNIT));
    let yes = Exit::Yield {
        value: Some(ValueId(pushed + 1)),
    };
    let no = branch(1, BranchKind::Leave, vec![ValueId(entry)]);
    let test = vec![
        step(Operation::LocalGet { local }),
        step(Operation::IntCompare {
            op: Comparison::Less,
            left: ValueId(index),
            right: ValueId(n + 1),
        }),
        step(Operation::If {
            condition: ValueId(index + 1),
            yes: arm(entry, steps, yes),
            no: arm(entry, vec![constant(UNIT)], no),
        }),
    ];
    vec![
        step(Operation::ArrayNew { elements: vec![] }),
        step(Operation::ArrayLen { array: source }),
        constant(ZERO),
        set(local, n + 3),
        step(Operation::Loop {
            initial: slots(index),
            body: Box::new(block(test, branch(0, BranchKind::Continue, slots(index)))),
        }),
    ]
}

fn get(record: u32, field: u32) -> Instruction {
    step(Operation::RecordGet {
        record: ValueId(record),
        field,
    })
}

fn record(fields: [(u32, u32); 3]) -> Instruction {
    let fields = fields.map(|(field, value)| RecordEntry {
        field,
        value: ValueId(value),
    });
    step(Operation::RecordNew {
        fields: fields.into(),
    })
}

/// Turns the rank entries in slot `n - 1` into rows with scores and spans.
fn hits(n: u32, local: u32) -> Vec<Instruction> {
    let entry = n + 6;
    let span = entry + 14;
    let coordinates = vec![
        get(span, 0),
        get(span, 1),
        get(span, 2),
        record([(1, span + 4), (2, span + 5), (0, span + 6)]),
    ];
    let mut steps = vec![
        get(entry, 0),
        get(entry, 1),
        step(Operation::ArrayGet {
            array: ValueId(0),
            index: ValueId(entry + 4),
            out_of_range: OutOfRange::Fault,
        }),
        get(entry, 2),
    ];
    steps.extend(mapping(
        entry + 8,
        entry + 7,
        LocalId(local + 1),
        coordinates,
    ));
    steps.push(record([(0, entry + 6), (1, entry + 5), (2, entry + 8)]));
    steps.push(record([(0, entry + 4), (1, entry + 13), (2, entry + 5)]));
    mapping(n, n - 1, LocalId(local), steps)
}

fn function(parameters: usize, instructions: Vec<Instruction>, result: u32) -> Function {
    Function {
        signature: TEXT,
        kind: FunctionKind::Pure,
        locals: vec![],
        body: Block {
            parameters: vec![TEXT; parameters],
            ..block(
                instructions,
                Exit::Return {
                    value: Some(ValueId(result)),
                },
            )
        },
        effects: EffectSummary::default(),
        calls: PlanKeys::new(),
        result_label: LabelExpr::Field { field: use_field() },
    }
}

/// Reads `fields` of a row into an array.
fn columns(fields: &[FieldId]) -> Function {
    let mut steps = Vec::new();
    let mut elements = Vec::new();
    for &field in fields {
        steps.push(step(Operation::RowResolve {
            relation: RELATION,
            row: ValueId(0),
        }));
        let row = ValueId(steps.len() as u32);
        steps.push(step(Operation::RowGet { row, field }));
        elements.push(ValueId(row.0 + 1));
    }
    steps.push(step(Operation::ArrayNew { elements }));
    let result = steps.len() as u32;
    function(1, steps, result)
}

fn ranks(keys: u32, target: u32, spec: SearchSpec) -> Instruction {
    step(Operation::SearchRanks {
        keys: ValueId(keys),
        target: ValueId(target),
        spec,
    })
}

fn text_spec() -> SearchSpec {
    SearchSpec::Text {
        weights: Some(vec![Number::new(2.0), Number::new(1.0)]),
        any: true,
        prefix: false,
    }
}

/// A search function that receives the rows, their keys and the target.
fn indexed(spec: SearchSpec) -> Function {
    let mut steps = vec![ranks(1, 2, spec)];
    steps.extend(hits(4, 0));
    function(3, steps, 4)
}

/// A search function that receives the rows and the target, and reads the keys.
fn recomputed(spec: SearchSpec) -> Function {
    let key = vec![
        step(Operation::RowResolve {
            relation: RELATION,
            row: ValueId(8),
        }),
        step(Operation::Call {
            function: COLUMNS,
            arguments: vec![ValueId(12)],
        }),
    ];
    let mut steps = mapping(2, 0, LocalId(0), key);
    steps.push(ranks(2, 1, spec));
    steps.extend(hits(8, 1));
    let mut function = function(2, steps, 8);
    function.calls = PlanKeys::from([COLUMNS]);
    function
}

fn target() -> QueryArgument {
    QueryArgument::Parameter { id: ParameterId(0) }
}

fn native() -> Operator {
    Operator::TextSearch {
        from: edge(0),
        index: INDEX,
        text: target(),
        mode: TextMatch::Any,
        prefix: false,
    }
}

fn by_index() -> Operator {
    Operator::IndexedSearch {
        sources: vec![IndexedSearchSource {
            from: edge(0),
            index: INDEX,
            parts: vec![],
            project: None,
        }],
        target: target(),
        rows: SEARCHED,
        function: SEARCH,
        site: SITE,
    }
}

fn by_scan() -> Operator {
    Operator::RecomputedSearch {
        from: edge(0),
        target: target(),
        function: SEARCH,
        direction: Direction::Descending,
    }
}

fn text_index() -> IndexDef {
    let field = |column, weight| TextSearchField {
        column,
        weight: Number::new(weight),
    };
    IndexDef::Text {
        site: SITE,
        fields: vec![field(FieldId(2), 2.0), field(FIELD, 1.0)],
        filter: None,
    }
}

fn search_index() -> IndexDef {
    IndexDef::Search {
        site: SITE,
        key: COLUMNS,
        filter: None,
        parts: vec![],
        spec: text_spec(),
    }
}

/// A plan whose query searches the second column of a relation, then the first.
fn searching(operator: Operator, index: IndexDef, search: Function) -> ExecutablePlan {
    let mut plan = empty_plan().executable;
    let fields = [FIELD, FieldId(2)];
    plan.types = vec![
        TypeDef::String,
        TypeDef::Row {
            fields: fields.map(|id| (id, typed(0))).into(),
        },
        TypeDef::Number,
    ];
    let literal = |value| Constant::Value { ty: TEXT, value };
    plan.constants = vec![
        literal(Literal::Unit),
        literal(Literal::Int { value: 0 }),
        literal(Literal::Int { value: 1 }),
    ];
    plan.functions = vec![columns(&[FieldId(2), FIELD]), search];
    let field = FieldDef {
        ty: typed(0),
        nested_path: None,
        storage: StorageClass::Column,
        default: None,
        floor: None,
        write_ceiling: None,
    };
    plan.relations.insert(
        RELATION,
        RelationDef {
            row_type: SEARCHED,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: fields.map(|id| (id, field.clone())).into(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: true,
            indexes: PlanTable::from([(INDEX, index)]),
            source: RelationSource::Stored,
        },
    );
    let node = |operator| QueryNode {
        row_type: SEARCHED,
        operator,
    };
    plan.queries.insert(
        QUERY,
        QueryDef {
            parameters: vec![],
            nodes: vec![node(Operator::Scan { relation: RELATION }), node(operator)],
            output: edge(1),
            viewer_dependent: false,
            inputs: Default::default(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    plan
}

/// The same search in each of its three forms.
fn forms() -> [ExecutablePlan; 3] {
    [
        searching(native(), text_index(), indexed(text_spec())),
        searching(by_index(), search_index(), indexed(text_spec())),
        searching(by_scan(), text_index(), recomputed(text_spec())),
    ]
}

fn recognized(plan: &ExecutablePlan) -> bool {
    plan.stored_text_search(&plan.queries[&QUERY]).is_some()
}

/// Asserts that no form of the search is recognized after `edit`.
fn refuses(edit: impl Fn(&mut ExecutablePlan)) {
    for (form, mut plan) in forms().into_iter().enumerate() {
        edit(&mut plan);
        assert!(!recognized(&plan), "form {form}");
    }
}

fn relation(plan: &mut ExecutablePlan) -> &mut RelationDef {
    plan.relations.get_mut(&RELATION).unwrap()
}

fn query(plan: &mut ExecutablePlan) -> &mut QueryDef {
    plan.queries.get_mut(&QUERY).unwrap()
}

/// Visits every block of a function, each before the blocks inside it.
fn blocks(block: &mut Block, visit: &mut impl FnMut(&mut Block)) {
    visit(block);
    for step in &mut block.instructions {
        match &mut step.operation {
            Operation::Block { arm } => blocks(&mut arm.body, visit),
            Operation::Loop { body, .. } => blocks(body, visit),
            Operation::If { yes, no, .. } => {
                blocks(&mut yes.body, visit);
                blocks(&mut no.body, visit);
            }
            _ => {}
        }
    }
}

#[test]
fn a_text_search_names_its_columns_in_search_order() {
    for (form, plan) in forms().iter().enumerate() {
        let query = &plan.queries[&QUERY];
        let search = plan.stored_text_search(query).expect("a stored search");
        assert_eq!(search.relation, RELATION);
        assert_eq!(search.fields, [FieldId(2), FIELD]);
        assert_eq!(search.spec, text_spec());
        assert_eq!(*search.target, target());
        assert_eq!(search.ranked, form > 0);
    }
}

// A function with the right types can still filter the rows, or change their
// order, scores or spans. An index must not answer in its place.
#[test]
fn a_function_that_differs_in_any_step_is_not_a_text_search() {
    for plan in &forms()[1..] {
        let mut lengths = Vec::new();
        blocks(&mut plan.functions[1].body.clone(), &mut |block| {
            lengths.push(block.instructions.len());
        });
        // The body, and five blocks in each map.
        assert!(matches!(lengths.len(), 11 | 16));
        for (target, &steps) in lengths.iter().enumerate() {
            let edited = |edit: &dyn Fn(&mut Block)| {
                let mut plan = plan.clone();
                let mut at = 0;
                blocks(&mut plan.functions[1].body, &mut |block| {
                    if at == target {
                        edit(block);
                    }
                    at += 1;
                });
                recognized(&plan)
            };
            assert!(edited(&|_| {}));
            for i in 0..steps {
                let replaced = edited(&|block| {
                    block.instructions[i].operation = Operation::Copy { value: ValueId(0) };
                });
                assert!(!replaced, "block {target}, replaced step {i}");
                let removed = edited(&|block| {
                    block.instructions.remove(i);
                });
                assert!(!removed, "block {target}, removed step {i}");
            }
            let exit = edited(&|block| block.exit = Exit::InvalidValue);
            assert!(!exit, "exit of block {target}");
        }
    }
}

#[test]
fn a_function_with_another_parameter_is_not_a_text_search() {
    for mut plan in forms().into_iter().skip(1) {
        plan.functions[1].body.parameters.push(TEXT);
        assert!(!recognized(&plan));
    }
}

#[test]
fn only_a_search_that_reads_every_row_of_a_space_can_use_an_index() {
    refuses(|plan| relation(plan).scope = Scope::PerUser);
    refuses(|plan| query(plan).row_set_mode = RowSetMode::Skip);
    refuses(|plan| {
        query(plan).guards.push(GuardedInput {
            parameter: ParameterId(0),
            path: vec![FIELD],
            consumer: SEARCH,
        });
    });
    refuses(|plan| {
        let nodes = &mut query(plan).nodes;
        nodes[0].operator = Operator::PointRead {
            relation: RELATION,
            reference: target(),
        };
    });
    refuses(|plan| {
        let nodes = &mut query(plan).nodes;
        nodes.truncate(1);
    });
    refuses(|plan| {
        let nodes = &mut query(plan).nodes;
        nodes[1].operator = Operator::Lookup {
            from: edge(0),
            field: FIELD,
        };
    });
}

#[test]
fn a_step_after_the_search_may_read_its_result_but_not_the_rows_around_it() {
    for (from, expected) in [(1, true), (0, false)] {
        for mut plan in forms() {
            query(&mut plan).nodes.push(QueryNode {
                row_type: SEARCHED,
                operator: Operator::Window {
                    from: edge(from),
                    spec: window(),
                },
            });
            assert_eq!(recognized(&plan), expected);
        }
    }
}

#[test]
fn only_required_text_columns_can_be_indexed() {
    let column = |edit: fn(&mut FieldType)| {
        refuses(|plan| edit(&mut relation(plan).fields.get_mut(&FIELD).unwrap().ty));
    };
    column(|ty| ty.optional = true);
    column(|ty| ty.ty = TypeId(2));
    column(|ty| ty.requires_integrity = Some(POLICY));
}

#[test]
fn an_index_must_cover_every_row_and_have_the_form_that_its_search_reads() {
    let recognized =
        |operator, index| recognized(&searching(operator, index, indexed(text_spec())));
    let mut filtered = text_index();
    if let IndexDef::Text { filter, .. } = &mut filtered {
        *filter = Some(COLUMNS);
    }
    assert!(!recognized(native(), filtered));

    let edited = |edit: fn(&mut IndexDef)| {
        let mut index = search_index();
        edit(&mut index);
        recognized(by_index(), index)
    };
    assert!(edited(|_| {}));
    assert!(!edited(|index| *index = text_index()));
    assert!(!edited(|index| {
        if let IndexDef::Search { filter, .. } = index {
            *filter = Some(COLUMNS);
        }
    }));
    assert!(!edited(|index| {
        if let IndexDef::Search { parts, .. } = index {
            parts.push(COLUMNS);
        }
    }));
    assert!(!edited(|index| {
        if let IndexDef::Search { key, .. } = index {
            *key = SEARCH;
        }
    }));
    assert!(!edited(|index| {
        if let IndexDef::Search { spec, .. } = index {
            *spec = SearchSpec::Vector {
                metric: Metric::Cosine,
            };
        }
    }));
}

#[test]
fn a_search_of_two_sources_or_of_projected_rows_is_not_stored() {
    let edited = |edit: fn(&mut Vec<IndexedSearchSource>)| {
        let mut operator = by_index();
        if let Operator::IndexedSearch { sources, .. } = &mut operator {
            edit(sources);
        }
        recognized(&searching(operator, search_index(), indexed(text_spec())))
    };
    assert!(edited(|_| {}));
    assert!(!edited(|sources| sources.push(sources[0].clone())));
    assert!(!edited(|sources| sources[0].project = Some(COLUMNS)));
}

#[test]
fn a_recomputed_search_needs_an_index_with_its_columns_and_weights() {
    let with = |index, spec| recognized(&searching(by_scan(), index, recomputed(spec)));
    let spec = |weights: Option<Vec<Number>>| SearchSpec::Text {
        weights,
        any: true,
        prefix: false,
    };
    assert!(with(text_index(), text_spec()));
    // Absent weights count each column once, which this index does not.
    assert!(!with(text_index(), spec(None)));
    assert!(!with(
        text_index(),
        spec(Some(vec![Number::new(1.0), Number::new(2.0)]))
    ));
    let mut reordered = text_index();
    if let IndexDef::Text { fields, .. } = &mut reordered {
        fields.reverse();
    }
    assert!(!with(reordered, text_spec()));
    assert!(!with(
        text_index(),
        SearchSpec::Vector {
            metric: Metric::Cosine
        }
    ));

    let mut plan = searching(by_scan(), text_index(), recomputed(text_spec()));
    plan.functions[1].calls.insert(SEARCH);
    assert!(!recognized(&plan));
}

// Only direct reads of the row's own columns, in order, name searched fields.
#[test]
fn a_key_that_computes_its_text_names_no_columns() {
    let fields = [FieldId(2), FIELD];
    let plan = searching(by_index(), search_index(), indexed(text_spec()));
    assert_eq!(plan.text_columns(COLUMNS, RELATION), Some(fields.into()));
    assert_eq!(plan.text_columns(COLUMNS, RelationId(9)), None);
    assert_eq!(plan.text_columns(FunctionId(9), RELATION), None);

    let edited = |edit: &dyn Fn(&mut Block)| {
        let mut plan = plan.clone();
        edit(&mut plan.functions[0].body);
        plan.text_columns(COLUMNS, RELATION)
    };
    for i in 0..5 {
        let copy = Operation::Copy { value: ValueId(0) };
        assert_eq!(
            edited(&|body| body.instructions[i].operation = copy.clone()),
            None
        );
    }
    assert_eq!(edited(&|body| body.instructions.clear()), None);
    assert_eq!(edited(&|body| body.parameters.push(TEXT)), None);
    assert_eq!(edited(&|body| body.exit = Exit::InvalidValue), None);
}

#[test]
fn an_operator_names_each_node_that_it_reads() {
    let function = COLUMNS;
    let site = SITE;
    let source = |node| IndexedSearchSource {
        from: edge(node),
        index: INDEX,
        parts: vec![],
        project: None,
    };
    let cases: Vec<(Operator, &[u32])> = vec![
        (Operator::Scan { relation: RELATION }, &[]),
        (
            Operator::Project {
                from: edge(3),
                sources: vec![edge(4), edge(5)],
                arguments: vec![],
                function,
                filter: false,
                first: false,
            },
            &[3, 4, 5],
        ),
        (
            Operator::Filter {
                from: edge(3),
                predicate: function,
            },
            &[3],
        ),
        (
            Operator::Join {
                left: edge(4),
                right: edge(3),
                on: vec![],
                kind: JoinKind::Inner,
                site,
            },
            &[4, 3],
        ),
        (
            Operator::Union {
                sources: vec![edge(5), edge(3)],
            },
            &[5, 3],
        ),
        (
            Operator::IndexedSearch {
                sources: vec![source(4), source(3)],
                target: target(),
                rows: SEARCHED,
                function,
                site,
            },
            &[4, 3],
        ),
    ];
    for (operator, expected) in cases {
        let mut nodes = Vec::new();
        operator.visit_inputs(|edge| nodes.push(edge.node.0));
        assert_eq!(nodes, expected);
        for node in 0..7 {
            assert_eq!(operator.reads(NodeId(node)), expected.contains(&node));
        }
    }
}

fn row_get(row: u32, field: FieldId) -> Instruction {
    let row = ValueId(row);
    step(Operation::RowGet { row, field })
}

/// The columns that a function of a row with these steps reads.
fn reads(steps: Vec<Instruction>) -> Option<PlanKeys<FieldId>> {
    reads_of(steps, |_| {})
}

fn reads_of(
    steps: Vec<Instruction>,
    edit: impl FnOnce(&mut ExecutablePlan),
) -> Option<PlanKeys<FieldId>> {
    let mut plan = searching(by_index(), search_index(), indexed(text_spec()));
    plan.functions.push(function(1, steps, 0));
    edit(&mut plan);
    plan.row_fields(FunctionId(2), RELATION, |_| true)
}

fn yielding(steps: Vec<Instruction>) -> Box<Arm> {
    arm(1, steps, Exit::Yield { value: None })
}

#[test]
fn t_search_38_a_function_of_a_row_names_the_columns_that_it_reads() {
    let first = Some(PlanKeys::from([FIELD]));
    let read = || vec![row_get(0, FIELD)];
    let both = Some(PlanKeys::from([FIELD, FieldId(2)]));
    assert_eq!(reads(vec![]), Some(PlanKeys::new()));
    assert_eq!(reads(vec![constant(UNIT)]), Some(PlanKeys::new()));
    assert_eq!(reads(columns(&[FieldId(2), FIELD]).body.instructions), both);

    // The row is followed into every block that an operation may run.
    let condition = ValueId(0);
    let other = || yielding(vec![row_get(0, FieldId(2))]);
    let nested = Operation::Block {
        arm: yielding(read()),
    };
    assert_eq!(reads(vec![step(nested)]), first);
    let branch = Operation::If {
        condition,
        yes: yielding(read()),
        no: other(),
    };
    assert_eq!(reads(vec![step(branch)]), both);
    let switch = Operation::Switch {
        value: condition,
        arms: PlanTable::from([(0, *yielding(read()))]),
        default: Some(other()),
    };
    assert_eq!(reads(vec![step(switch)]), both);
    let repeat = Operation::Loop {
        initial: slots(1),
        body: Box::new(block(read(), Exit::Yield { value: None })),
    };
    assert_eq!(reads(vec![step(repeat)]), first);

    // It is followed into a call, and not into the comparison of a sort.
    let call = |row| Operation::Call {
        function: COLUMNS,
        arguments: vec![ValueId(row)],
    };
    assert_eq!(reads(vec![step(call(0)), step(call(0))]), both);
    assert_eq!(reads(vec![constant(UNIT), step(call(1))]), None);
    let sort = |compare| {
        let array = ValueId(0);
        let captures = vec![];
        step(Operation::ArraySort {
            array,
            compare,
            captures,
        })
    };
    assert_eq!(reads(vec![sort(COLUMNS)]), None);
    let compared = reads_of(vec![sort(FunctionId(3))], |plan| {
        plan.functions.push(function(2, vec![constant(UNIT)], 2));
    });
    assert_eq!(compared, Some(PlanKeys::new()));
}

#[test]
fn t_search_38_a_row_is_found_again_in_a_record_that_holds_it() {
    let held = |field| {
        reads(vec![
            constant(UNIT),
            record([(0, 0), (1, 1), (2, 1)]),
            record([(0, 1), (1, 2), (2, 1)]),
            get(3, 1),
            get(4, field),
            row_get(5, FIELD),
        ])
    };
    assert_eq!(held(0), Some(PlanKeys::from([FIELD])));
    assert_eq!(held(1), None);
    assert_eq!(
        reads(vec![constant(UNIT), get(1, 0), row_get(2, FIELD)]),
        None
    );

    // A record that holds the row in too many places is not followed.
    let wide = |places| {
        let fields = (0..places).map(|field| RecordEntry {
            field,
            value: ValueId(0),
        });
        let fields = fields.collect();
        reads(vec![
            step(Operation::RecordNew { fields }),
            get(1, 0),
            row_get(2, FIELD),
        ])
    };
    assert_eq!(wide(15), Some(PlanKeys::from([FIELD])));
    assert_eq!(wide(16), None);
}

#[test]
fn t_search_38_a_function_that_needs_more_than_its_row_names_no_columns() {
    let library = |op| Operation::Library {
        op,
        arguments: vec![ValueId(0)],
        regex: None,
    };
    assert_eq!(
        reads(vec![step(library(LibraryOpId(1)))]),
        Some(PlanKeys::new())
    );
    assert_eq!(
        reads(vec![step(library(LibraryOpId::JSON_PARSE))]),
        Some(PlanKeys::new())
    );
    for operation in [
        library(LibraryOpId::SPACE_MEMBERS),
        Operation::RowExists { row: ValueId(0) },
        Operation::RowScan { relation: RELATION },
        Operation::RowResolve {
            relation: RelationId(9),
            row: ValueId(0),
        },
        Operation::MyRole {
            viewer: ValueId(0),
            reference: None,
        },
        Operation::Call {
            function: FunctionId(9),
            arguments: vec![],
        },
    ] {
        assert_eq!(reads(vec![step(operation.clone())]), None, "{operation:?}");
    }

    let read = |edit: fn(&mut ExecutablePlan)| reads_of(vec![row_get(0, FIELD)], edit);
    let column = |edit: fn(&mut FieldDef)| {
        reads_of(vec![row_get(0, FIELD)], |plan| {
            edit(relation(plan).fields.get_mut(&FIELD).unwrap());
        })
    };
    assert!(read(|_| {}).is_some());
    assert!(column(|field| field.storage = StorageClass::Packed).is_some());
    assert_eq!(column(|field| field.storage = StorageClass::Presence), None);
    assert_eq!(
        column(|field| field.ty.requires_integrity = Some(POLICY)),
        None
    );
    assert_eq!(
        read(|plan| drop(relation(plan).fields.remove(&FIELD))),
        None
    );
    // A field that each person sets has no value in the row.
    let personal = read(|plan| {
        let column = FieldUse {
            relation: RELATION,
            field: FIELD,
        };
        plan.interface.field_scopes.insert(column, Scope::PerUser);
    });
    assert_eq!(personal, None);
}

#[test]
fn a_walk_over_a_function_ends_when_its_steps_are_not_paid_for() {
    let mut plan = searching(by_index(), search_index(), indexed(text_spec()));
    let call = Operation::Call {
        function: COLUMNS,
        arguments: vec![ValueId(0)],
    };
    let calls = |n| vec![step(call.clone()); n];
    let mut cost = |n| {
        plan.functions.truncate(2);
        plan.functions.push(function(1, calls(n), 0));
        let mut paid = 0;
        let fields = plan.row_fields(FunctionId(2), RELATION, |steps| {
            paid += steps;
            true
        });
        assert!(fields.is_some());
        for limit in 0..paid {
            let mut left = limit;
            let fields = plan.row_fields(FunctionId(2), RELATION, |steps| {
                let enough = steps <= left;
                left = left.saturating_sub(steps);
                enough
            });
            assert_eq!(fields, None, "with {limit} of {paid} steps");
        }
        paid
    };
    let (one, two, three) = (cost(1), cost(2), cost(3));
    // A call with the same arguments is walked once.
    assert_eq!(three - two, two - one);
    assert!(two - one < columns(&[FieldId(2), FIELD]).body.instructions.len());
}

#[test]
fn a_function_that_returns_an_array_literal_names_its_length() {
    let mut plan = searching(by_index(), search_index(), indexed(text_spec()));
    assert_eq!(plan.literal_length(COLUMNS), Some(2));
    assert_eq!(plan.literal_length(SEARCH), None);
    assert_eq!(plan.literal_length(FunctionId(9)), None);
    let whole = plan.functions[0].body.clone();
    plan.functions[0].body.exit = Exit::Return {
        value: Some(ValueId(0)),
    };
    assert_eq!(plan.literal_length(COLUMNS), None);
    plan.functions[0].body = whole;
    plan.functions[0].body.instructions.clear();
    assert_eq!(plan.literal_length(COLUMNS), None);
}

#[test]
fn t_search_39_a_search_over_filtered_rows_names_the_functions_of_its_index() {
    let (key, admits, compared, shown) = (COLUMNS, FunctionId(2), FunctionId(3), FunctionId(4));
    let value = QueryArgument::Parameter { id: ParameterId(1) };
    let mut operator = by_index();
    if let Operator::IndexedSearch { sources, .. } = &mut operator {
        sources[0].parts = vec![value.clone()];
        sources[0].project = Some(shown);
    }
    let mut index = search_index();
    if let IndexDef::Search { filter, parts, .. } = &mut index {
        *filter = Some(admits);
        *parts = vec![compared];
    }
    let plan = searching(operator, index, indexed(text_spec()));
    let search = plan
        .computed_text_search(&plan.queries[&QUERY])
        .expect("a computed search");
    assert_eq!(search.relation, RELATION);
    assert_eq!((search.key, search.filter), (key, Some(admits)));
    assert_eq!(search.parts, [(compared, &value)]);
    assert_eq!(search.project, Some(shown));
    assert_eq!(*search.spec, text_spec());
    assert_eq!(*search.target, target());

    let refused = |edit: &dyn Fn(&mut ExecutablePlan)| {
        let mut plan = plan.clone();
        edit(&mut plan);
        let search = plan.computed_text_search(&plan.queries[&QUERY]);
        assert!(search.is_none());
    };
    refused(&|plan| query(plan).row_set_mode = RowSetMode::Skip);
    refused(&|plan| query(plan).nodes[1].operator = native());
    refused(&|plan| {
        relation(plan).source = RelationSource::Occurrences {
            member: FIELD,
            order: FieldId(2),
        };
    });
    refused(&|plan| *relation(plan).indexes.get_mut(&INDEX).unwrap() = text_index());
    refused(&|plan| {
        if let Operator::IndexedSearch { sources, .. } = &mut query(plan).nodes[1].operator {
            sources.push(sources[0].clone());
        }
    });
    refused(&|plan| {
        if let IndexDef::Search { spec, .. } = relation(plan).indexes.get_mut(&INDEX).unwrap() {
            let metric = Metric::Cosine;
            *spec = SearchSpec::Vector { metric };
        }
    });
    // The query's own function must rank by the same rule as the index.
    refused(&|plan| {
        plan.functions[1] = indexed(SearchSpec::Text {
            weights: None,
            any: true,
            prefix: false,
        });
    });
    refused(&|plan| plan.functions[1].body.instructions.clear());
}

// SEARCH-33. An ordinary typed response takes precedence over the byte
// column, even when the request has the parameters of an embedding.
#[test]
fn an_embedding_request_has_a_byte_response_only_for_the_declared_shape() {
    let mut plan = generated_plan(0).executable;
    let rule = RuleId(0);
    let bytes = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bytes);
    let parameters = &mut plan.queries.get_mut(&QUERY).unwrap().parameters;
    for (parameter, ty) in parameters.iter_mut().zip([TypeId(3), bytes]) {
        parameter.source = ParameterSource::Caller;
        parameter.ty = ty;
    }
    assert!(plan.queries[&QUERY].takes_arguments());
    plan.effects.get_mut(&EFFECT).unwrap().repeatable = true;
    assert_eq!(plan.response_field(rule), None);
    plan.rules.get_mut(&rule).unwrap().trigger = RuleTrigger::Demand { view: VIEW };
    assert_eq!(plan.embedding_sink(rule), Some("registry-key"));
    assert_eq!(plan.response_field(rule), Some(FieldId(10)));

    let mut response = plan.relations[&RELATION].clone();
    let field = response.fields[&FIELD].clone();
    let ty = field.ty.ty;
    response.fields.insert(ExecutablePlan::REPLY, field);
    plan.relations.insert(RelationId(rule.0), response);
    assert_eq!(plan.reply(rule), Some(ty));
    assert_eq!(plan.response_field(rule), Some(ExecutablePlan::REPLY));
    assert_eq!(plan.embedding_sink(rule), None);
    plan.relations.remove(&RelationId(rule.0));

    plan.effects.get_mut(&EFFECT).unwrap().repeatable = false;
    assert_eq!(plan.response_field(rule), None);
    plan.effects.get_mut(&EFFECT).unwrap().repeatable = true;
    let digest = |plan: &mut ExecutablePlan, source, ty| {
        let parameter = &mut plan.queries.get_mut(&QUERY).unwrap().parameters[1];
        parameter.source = source;
        parameter.ty = ty;
        plan.response_field(rule)
    };
    assert_eq!(digest(&mut plan, ParameterSource::Viewer, bytes), None);
    assert_eq!(digest(&mut plan, ParameterSource::Caller, TypeId(3)), None);
    plan.queries.get_mut(&QUERY).unwrap().parameters.pop();
    assert_eq!(plan.response_field(rule), None);
}

// A per-space request cannot use a person's inputs, including through
// a view that itself reads an input.
#[test]
fn a_demand_query_keeps_the_scope_of_the_fields_and_views_that_it_reads() {
    let mut plan = generated_plan(0).executable;
    let input = InputId(1);
    plan.relations.get_mut(&RELATION).unwrap().scope = Scope::PerSpace;
    plan.inputs.get_mut(&input).unwrap().scope = Some(Scope::PerUser);
    let mut query = plan.queries[&QUERY].clone();
    query.nodes.truncate(1);
    query.guards.clear();
    query.parameters.clear();
    let check = |plan: &ExecutablePlan, query: &QueryDef, shared| {
        assert_eq!(plan.issue_scope_allows(query, Scope::PerSpace), shared);
        assert!(plan.issue_scope_allows(query, Scope::PerUser));
    };
    query.inputs = [ViewInput::Relation { relation: RELATION }].into();
    check(&plan, &query, true);
    for source in [
        ViewInput::Viewer,
        ViewInput::Binding { input },
        ViewInput::BindingRelation {
            input,
            relation: RELATION,
        },
        ViewInput::MirrorPosition { input },
        ViewInput::Members {
            collection: CollectionSource::Binding { input },
            interface: InterfaceId(0),
        },
    ] {
        query.inputs = [source].into();
        check(&plan, &query, false);
    }
    plan.queries.insert(QUERY, query.clone());
    query.inputs = [ViewInput::View { view: VIEW }].into();
    check(&plan, &query, false);
    plan.inputs.get_mut(&input).unwrap().scope = Some(Scope::PerSpace);
    check(&plan, &query, true);

    plan.interface
        .field_scopes
        .insert(use_field(), Scope::PerUser);
    for source in [
        ViewInput::Override { field: use_field() },
        ViewInput::ThroughField {
            field: use_field(),
            target: RELATION,
        },
        ViewInput::Members {
            collection: CollectionSource::Field { field: use_field() },
            interface: InterfaceId(0),
        },
    ] {
        query.inputs = [source].into();
        check(&plan, &query, false);
    }
    query.inputs.clear();
    query.nodes[0].operator = Operator::Present { field: use_field() };
    assert!(query.reads_presence());
    assert!(!plan.issue_scope_allows(&query, Scope::PerUser));
}
