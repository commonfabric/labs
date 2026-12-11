//! Generated handlers exercise every instruction and exit of the full IR.

use super::*;

fn variant(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}")
        .split([' ', '{'])
        .next()
        .unwrap()
        .to_owned()
}

fn inventory(name: &str) -> BTreeSet<String> {
    let schema = include_str!("../../../../ir/src/plan/function.rs");
    let body = schema.split_once(&format!("    {name} {{\n")).unwrap().1;
    body.split_once("\n    }")
        .unwrap()
        .0
        .lines()
        .filter_map(|line| line.split_once(" => "))
        .map(|(_, variant)| variant.split([' ', ',']).next().unwrap().to_owned())
        .collect()
}

fn coverage(block: &Block, operations: &mut BTreeSet<String>, exits: &mut BTreeSet<String>) {
    exits.insert(variant(&block.exit));
    for instruction in &block.instructions {
        let operation = &instruction.operation;
        operations.insert(variant(operation));
        match operation {
            Operation::Block { arm } => coverage(&arm.body, operations, exits),
            Operation::If { yes, no, .. } => {
                coverage(&yes.body, operations, exits);
                coverage(&no.body, operations, exits);
            }
            Operation::Loop { body, .. } => coverage(body, operations, exits),
            Operation::Switch { arms, default, .. } => {
                for arm in arms.values().chain(default.iter().map(Box::as_ref)) {
                    coverage(&arm.body, operations, exits);
                }
            }
            _ => {}
        }
    }
}

fn arithmetic(body: &mut Body, integer: ValueId, number: ValueId, decimal: ValueId) {
    use Operation::*;
    for operation in [
        NumberArithmetic {
            op: Arithmetic::Power,
            left: number,
            right: number,
        },
        NumberCompare {
            op: Comparison::Equal,
            left: number,
            right: number,
        },
        NumberNegate { value: number },
        IntArithmetic {
            op: Arithmetic::Add,
            left: integer,
            right: integer,
        },
        IntCompare {
            op: Comparison::Equal,
            left: integer,
            right: integer,
        },
        IntNegate { value: integer },
        DecimalArithmetic {
            op: Arithmetic::Divide,
            left: decimal,
            right: decimal,
            scale: 2,
            rounding: None,
        },
        DecimalCompare {
            op: Comparison::Equal,
            left: decimal,
            right: decimal,
        },
        DecimalNegate { value: decimal },
        Convert {
            from: NumericType::Number,
            to: NumericType::Int,
            value: number,
            loss: ConversionLoss::Fault,
        },
    ] {
        body.add(operation, Some(OTHER));
    }
}

fn compounds(body: &mut Body, number: ValueId, integer: ValueId, compare: FunctionId) {
    use Operation::*;
    let zero = body.add(constant(3), Some(INT));
    let a = body.add(
        ArrayNew {
            elements: vec![number, number],
        },
        Some(OTHER),
    );
    let m = body.add(
        MapNew {
            entries: vec![MapEntry {
                key: zero,
                value: integer,
            }],
        },
        Some(OTHER),
    );
    let s = body.add(SetNew { values: vec![zero] }, Some(OTHER));
    let o = body.add(OptionalSome { value: integer }, Some(OTHER));
    body.add(OptionalIsSome { value: o }, Some(BOOL));
    body.add(OptionalGet { value: o }, Some(INT));
    body.add(OptionalNone, Some(OTHER));
    let fields = vec![RecordEntry {
        field: FIELD.0,
        value: integer,
    }];
    let r = body.add(
        RecordNew {
            fields: fields.clone(),
        },
        Some(OTHER),
    );
    body.add(
        RecordGet {
            record: r,
            field: FIELD.0,
        },
        Some(INT),
    );
    body.add(RecordWith { record: r, fields }, Some(OTHER));
    let u = body.add(
        UnionNew {
            tag: 0,
            value: integer,
        },
        Some(OTHER),
    );
    let tag = body.add(UnionTag { value: u }, Some(OTHER));
    body.add(
        EnumEq {
            left: tag,
            right: tag,
        },
        Some(BOOL),
    );
    body.add(UnionGet { union: u, tag: 0 }, Some(INT));
    body.add(
        Switch {
            value: tag,
            arms: BTreeMap::from([(0, *Body::new(&[]).arm(&[], yield_unit()))]),
            default: None,
        },
        None,
    );
    for operation in [
        ArrayLen { array: a },
        ArrayGet {
            array: a,
            index: zero,
            out_of_range: OutOfRange::Fault,
        },
        ArrayPush {
            array: a,
            value: number,
        },
        ArraySet {
            array: a,
            index: zero,
            value: number,
        },
        ArraySlice {
            array: a,
            start: zero,
            end: None,
        },
        ArrayConcat { arrays: vec![a] },
        ArrayPop { array: a },
        ArrayShift { array: a },
        ArraySplice {
            array: a,
            start: zero,
            delete: zero,
            insert: vec![number],
        },
        ArrayReverse { array: a },
        ArrayFill {
            array: a,
            value: number,
            start: zero,
            end: None,
        },
        ArraySort {
            array: a,
            compare,
            captures: Vec::new(),
        },
        MapGet { map: m, key: zero },
        MapSet {
            map: m,
            key: integer,
            value: integer,
        },
        MapHas { map: m, key: zero },
        MapDelete {
            map: m,
            key: integer,
        },
        MapSize { map: m },
        MapEntries { map: m },
        MapClear { map: m },
        SetAdd {
            set: s,
            value: integer,
        },
        SetHas {
            set: s,
            value: zero,
        },
        SetDelete {
            set: s,
            value: integer,
        },
        SetSize { set: s },
        SetValues { set: s },
        SetClear { set: s },
    ] {
        body.add(operation, Some(OTHER));
    }
    body.add(Copy { value: a }, Some(OTHER));
    let vector = body.add(ToVector { numbers: a }, Some(OTHER));
    body.add(
        Distance {
            left: vector,
            right: vector,
            metric: Metric::Euclidean,
        },
        Some(NUMBER),
    );
}

fn boundaries(body: &mut Body, integer: ValueId) {
    use Operation::*;
    let row = v(1);
    let reference = v(2);
    let handle = v(3);
    let query = QueryId(0);
    let sub_plan = SubPlanUseId(0);
    let cardinality = Cardinality::Many;
    let record = body.add(
        RecordNew {
            fields: vec![RecordEntry {
                field: FIELD.0,
                value: integer,
            }],
        },
        Some(OTHER),
    );
    let new_row = body.add(
        RowCreate {
            relation: RELATION,
            site: SiteId([3; 32]),
            record,
        },
        Some(OTHER),
    );
    let pattern = body.add(PatternRef { sub_plan }, Some(OTHER));
    let pattern = body.add(
        PatternBind {
            reference: pattern,
            bindings: BTreeMap::from([(InputId(0), integer)]),
        },
        Some(OTHER),
    );
    let occurrence = body.add(
        CollectionAppend {
            collection: handle,
            value: row,
        },
        Some(OTHER),
    );
    for operation in [
        RefEq {
            left: row,
            right: new_row,
        },
        RowGet {
            row: new_row,
            field: FIELD,
        },
        RowExists { row: new_row },
        FieldGet { reference },
        Query {
            query,
            arguments: Vec::new(),
            cardinality: cardinality.clone(),
        },
        QueryRef {
            reference: handle,
            arguments: Vec::new(),
            cardinality: cardinality.clone(),
        },
        TextSearch {
            query,
            arguments: Vec::new(),
        },
        Nearest {
            query,
            arguments: Vec::new(),
        },
        CollectionRead { collection: handle },
        CollectionPointRead {
            collection: handle,
            reference: row,
        },
        OutputRead {
            output: handle,
            cardinality,
        },
        LabelMeets {
            value: integer,
            requirement: PolicyId(0),
        },
        Context {
            value: ContextValue::Time,
        },
        CollectionInsert {
            collection: handle,
            value: row,
            before: occurrence,
        },
        InstanceCreate {
            sub_plan,
            bindings: BTreeMap::new(),
        },
        InstanceCreateRef {
            sub_plan,
            reference: pattern,
            bindings: BTreeMap::new(),
        },
    ] {
        body.add(operation, Some(OTHER));
    }
    let reason = body.add(
        ReasonOf {
            input: ParameterId(0),
        },
        Some(OTHER),
    );
    body.add(
        ReasonIs {
            value: reason,
            reason: UnavailableReason::Pending,
        },
        Some(BOOL),
    );
    for operation in [
        RowSet {
            row: new_row,
            field: FIELD,
            value: integer,
        },
        FieldSet {
            reference,
            value: integer,
        },
        RowRemove { row: new_row },
        CollectionMove {
            collection: handle,
            occurrence,
            before: None,
        },
        CollectionRemove {
            collection: handle,
            occurrence,
        },
        Send {
            handler: HandlerId(0),
            event: integer,
        },
        SendMember {
            member: handle,
            interface: InterfaceId(0),
            verb: VerbId(0),
            event: integer,
        },
        SendVerb {
            reference: handle,
            event: integer,
        },
        Enqueue {
            effect: EffectId(0),
            request: integer,
        },
    ] {
        body.add(operation, None);
    }
}

fn install(fixture: &mut Fixture) -> (ExecutablePlan, HandlerId, Vec<Datum>) {
    let mut plan = plan();
    plan.constants.extend([
        Constant::Value {
            ty: INT,
            value: Literal::Int { value: 0 },
        },
        Constant::Value {
            ty: NUMBER,
            value: Literal::Number {
                value: Number::new(2.0),
            },
        },
        Constant::Value {
            ty: OTHER,
            value: Literal::Decimal {
                coefficient: 200,
                scale: 2,
            },
        },
        Constant::Value {
            ty: TEXT,
            value: Literal::String {
                value: text("[1,2]"),
            },
        },
        Constant::Regex {
            source: text("^\\["),
            global: false,
            ignore_case: false,
            multiline: false,
            dot_all: false,
            unicode: true,
        },
    ]);
    plan.sub_plans.insert(
        SubPlanUseId(0),
        SubPlanUse {
            site: SiteId([4; 32]),
            target: SubPlanTarget::Plan {
                hash: PlanHash([0; 32]),
            },
            bindings: BTreeMap::new(),
            mode: SubPlanMode::Once,
        },
    );
    let mut compare = Body::new(&[NUMBER, NUMBER]);
    let order = compare.add(
        Operation::NumberArithmetic {
            op: Arithmetic::Subtract,
            left: v(0),
            right: v(1),
        },
        Some(NUMBER),
    );
    plan.functions.push(function(
        compare.finish(ret(order.0)),
        &[],
        FunctionKind::Pure,
    ));
    let mut body = Body::new(&[BOOL, OTHER, OTHER, OTHER]);
    let integer = body.add(constant(0), Some(INT));
    let number = body.add(constant(4), Some(NUMBER));
    let decimal = body.add(constant(5), Some(OTHER));
    let source = body.add(constant(6), Some(TEXT));
    arithmetic(&mut body, integer, number, decimal);
    compounds(&mut body, number, integer, FunctionId(0));
    boundaries(&mut body, integer);
    for (op, arguments, regex) in [
        (0, vec![source, number], None),
        (1, vec![number], None),
        (2, vec![source], Some(ConstantId(7))),
        (3, vec![source], None),
        (4, vec![source], None),
    ] {
        body.add(
            Operation::Library {
                op: LibraryOpId(op),
                arguments,
                regex,
            },
            Some(OTHER),
        );
    }
    let null = body.add(Operation::Null, Some(OTHER));
    body.add(
        Operation::LocalSet {
            local: LocalId(0),
            value: null,
        },
        None,
    );
    body.add(Operation::LocalGet { local: LocalId(0) }, Some(OTHER));
    let negated = body.add(Operation::Not { value: v(0) }, Some(BOOL));
    let both = body.add(
        Operation::BoolEq {
            left: negated,
            right: v(0),
        },
        Some(BOOL),
    );
    let leave = Branch {
        depth: 0,
        kind: BranchKind::Leave,
        arguments: Vec::new(),
    };
    body.add(
        Operation::Block {
            arm: Body::new(&[BOOL]).arm(
                &[both],
                Exit::BranchIf {
                    condition: v(0),
                    yes: leave.clone(),
                    no: leave,
                },
            ),
        },
        None,
    );
    body.add(
        Operation::Call {
            function: FunctionId(0),
            arguments: vec![number, number],
        },
        Some(NUMBER),
    );
    let main = handler(&mut plan, body.finish(ret(integer.0)), &[OTHER]);

    let handle = fixture.row.id;
    for destination in [
        Destination::Collection(handle),
        Destination::Instance(SubPlanUseId(0)),
        Destination::Member(InterfaceId(0), VerbId(0)),
        Destination::Verb(handle),
    ] {
        fixture.world.destinations.insert(
            destination,
            WritePolicy {
                ceiling: fixture.public.clone(),
                integrity: None,
            },
        );
    }
    fixture
        .world
        .destinations
        .get_mut(&Destination::Effect(EffectId(0)))
        .unwrap()
        .ceiling = fixture.public.clone();
    fixture
        .world
        .destinations
        .get_mut(&Destination::Handler(HandlerId(0)))
        .unwrap()
        .ceiling = fixture.public.clone();
    fixture
        .world
        .integrity
        .insert(PolicyId(0), fixture.reader.clone());
    fixture
        .world
        .context
        .insert(ContextValue::Time, fixture.public(Value::Time(0)));
    fixture.world.reasons.insert(
        ParameterId(0),
        fixture.public(Value::Reason(UnavailableReason::Pending)),
    );
    let args = vec![
        fixture.public(Value::Bool(true)),
        fixture.link(),
        fixture.public(Value::Reference(Reference::Field {
            row: fixture.row.clone(),
            field: FIELD,
            writable: true,
        })),
        fixture.public(Value::Reference(Reference::Handle(handle))),
    ];
    (plan, main, args)
}

#[test]
fn t_verify_3_generator_covers_the_full_ir_instruction_and_exit_inventory() {
    let mut fixture = Fixture::new();
    let (plan, handler, args) = install(&mut fixture);
    let mut operations = BTreeSet::new();
    let mut exits = BTreeSet::new();
    for function in &plan.functions {
        coverage(&function.body, &mut operations, &mut exits);
    }
    for scenario in [Scenario::Early, Scenario::Assertion, Scenario::Fuel] {
        for function in generated(scenario, 17).0.functions {
            coverage(&function.body, &mut operations, &mut exits);
        }
    }
    assert_eq!(operations, inventory("Operation"));
    assert_eq!(exits, inventory("Exit"));
    let run = fixture.run(&plan, handler, args, 100_000);
    assert_eq!(*run.result.unwrap().value, Value::Int(17));
    assert_eq!(run.changes.len(), 14);
}
