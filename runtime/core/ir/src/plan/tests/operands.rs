//! Checks which values the operations of a block use.

use super::*;
use Operation::*;

/// Values from here on belong to a nested block.
const NESTED: u32 = 1000;

fn block() -> Block {
    Block {
        parameters: vec![],
        result: None,
        instructions: vec![Instruction {
            result: None,
            operation: Not {
                value: ValueId(NESTED),
            },
        }],
        exit: Exit::Yield {
            value: Some(ValueId(NESTED + 1)),
        },
    }
}

fn arm(argument: ValueId) -> Arm {
    Arm {
        arguments: vec![argument],
        body: block(),
    }
}

/// Every operation, with a different number for each value it uses.
fn operations() -> Vec<Operation> {
    let mut last = 0;
    let mut v = || {
        last += 1;
        ValueId(last)
    };
    vec![
        Constant {
            constant: ConstantId(0),
        },
        Not { value: v() },
        BoolEq {
            left: v(),
            right: v(),
        },
        NumberArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
        },
        IntArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
        },
        DecimalArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
            scale: 0,
            rounding: None,
        },
        NumberCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        IntCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        DecimalCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        NumberNegate { value: v() },
        IntNegate { value: v() },
        DecimalNegate { value: v() },
        Convert {
            from: NumericType::Int,
            to: NumericType::Int,
            value: v(),
            loss: ConversionLoss::Fault,
        },
        Library {
            op: LibraryOpId(0),
            arguments: vec![v(), v()],
            regex: None,
        },
        RecordNew {
            fields: vec![RecordEntry {
                field: 0,
                value: v(),
            }],
        },
        RecordGet {
            record: v(),
            field: 0,
        },
        RecordWith {
            record: v(),
            fields: vec![RecordEntry {
                field: 0,
                value: v(),
            }],
        },
        OptionalNone,
        OptionalSome { value: v() },
        OptionalIsSome { value: v() },
        OptionalGet { value: v() },
        UnionNew { tag: 0, value: v() },
        UnionTag { value: v() },
        UnionGet { union: v(), tag: 0 },
        EnumEq {
            left: v(),
            right: v(),
        },
        ArrayNew {
            elements: vec![v(), v()],
        },
        ArrayLen { array: v() },
        ArrayGet {
            array: v(),
            index: v(),
            out_of_range: OutOfRange::Fault,
        },
        ArrayPush {
            array: v(),
            value: v(),
        },
        ArraySet {
            array: v(),
            index: v(),
            value: v(),
        },
        ArraySlice {
            array: v(),
            start: v(),
            end: Some(v()),
        },
        ArrayConcat {
            arrays: vec![v(), v()],
        },
        MapNew {
            entries: vec![MapEntry {
                key: v(),
                value: v(),
            }],
        },
        MapGet { map: v(), key: v() },
        MapSet {
            map: v(),
            key: v(),
            value: v(),
        },
        MapHas { map: v(), key: v() },
        MapDelete { map: v(), key: v() },
        MapSize { map: v() },
        MapEntries { map: v() },
        SetNew {
            values: vec![v(), v()],
        },
        SetAdd {
            set: v(),
            value: v(),
        },
        SetHas {
            set: v(),
            value: v(),
        },
        SetDelete {
            set: v(),
            value: v(),
        },
        SetSize { set: v() },
        SetValues { set: v() },
        RefEq {
            left: v(),
            right: v(),
        },
        RowGet {
            row: v(),
            field: FIELD,
        },
        RowExists { row: v() },
        FieldGet { reference: v() },
        Query {
            query: QUERY,
            arguments: vec![v(), v()],
            cardinality: Cardinality::Many,
        },
        RowCreate {
            relation: RELATION,
            site: SITE,
            record: v(),
        },
        RowSet {
            row: v(),
            field: FIELD,
            value: v(),
        },
        RowRemove { row: v() },
        FieldSet {
            reference: v(),
            value: v(),
        },
        CollectionAppend {
            collection: v(),
            value: v(),
        },
        CollectionInsert {
            collection: v(),
            value: v(),
            before: v(),
        },
        CollectionMove {
            collection: v(),
            occurrence: v(),
            before: Some(v()),
        },
        CollectionRemove {
            collection: v(),
            occurrence: v(),
        },
        InstanceCreate {
            sub_plan: SubPlanUseId(0),
            bindings: [(InputId(0), v())].into(),
        },
        PatternRef {
            sub_plan: SubPlanUseId(0),
        },
        PatternBind {
            reference: v(),
            bindings: [(InputId(0), v())].into(),
        },
        InstanceCreateRef {
            sub_plan: SubPlanUseId(0),
            reference: v(),
            bindings: [(InputId(0), v())].into(),
        },
        LabelMeets {
            value: v(),
            requirement: POLICY,
        },
        ReasonOf {
            input: ParameterId(0),
        },
        Send {
            handler: HANDLER,
            event: v(),
        },
        Enqueue {
            effect: EFFECT,
            request: v(),
        },
        SendMember {
            member: v(),
            interface: InterfaceId(0),
            verb: VerbId(0),
            event: v(),
        },
        SendVerb {
            reference: v(),
            event: v(),
        },
        Context {
            value: ContextValue::Time,
        },
        LocalGet { local: LocalId(0) },
        LocalSet {
            local: LocalId(0),
            value: v(),
        },
        Block {
            arm: Box::new(arm(v())),
        },
        If {
            condition: v(),
            yes: Box::new(arm(v())),
            no: Box::new(arm(v())),
        },
        Switch {
            value: v(),
            arms: [(0, arm(v()))].into(),
            default: Some(Box::new(arm(v()))),
        },
        Loop {
            initial: vec![v(), v()],
            body: Box::new(block()),
        },
        Call {
            function: FunctionId(0),
            arguments: vec![v(), v()],
        },
        ToVector { numbers: v() },
        Distance {
            left: v(),
            right: v(),
            metric: Metric::Cosine,
        },
        TextSearch {
            query: QUERY,
            arguments: vec![v(), v()],
        },
        Nearest {
            query: QUERY,
            arguments: vec![v(), v()],
        },
        Copy { value: v() },
        QueryRef {
            reference: v(),
            arguments: vec![v(), v()],
            cardinality: Cardinality::Many,
        },
        ArrayPop { array: v() },
        ArrayShift { array: v() },
        ArraySplice {
            array: v(),
            start: v(),
            delete: v(),
            insert: vec![v(), v()],
        },
        ArrayReverse { array: v() },
        ArrayFill {
            array: v(),
            value: v(),
            start: v(),
            end: Some(v()),
        },
        ArraySort {
            array: v(),
            compare: FunctionId(0),
            captures: vec![v(), v()],
        },
        MapClear { map: v() },
        SetClear { set: v() },
        CollectionRead { collection: v() },
        OutputRead {
            output: v(),
            cardinality: Cardinality::Many,
        },
        ReasonIs {
            value: v(),
            reason: UnavailableReason::Pending,
        },
        CollectionPointRead {
            collection: v(),
            reference: v(),
        },
        Null,
        ContextNumber { value: v() },
        RequireIntegrity {
            value: v(),
            meets: v(),
        },
        SearchRanks {
            keys: v(),
            target: v(),
            spec: SearchSpec::Vector {
                metric: Metric::Cosine,
            },
        },
        RowScan { relation: RELATION },
        RowResolve {
            relation: RELATION,
            row: v(),
        },
        RowMoveAfter {
            row: v(),
            previous: v(),
        },
        Embedding {
            sink: "embed".into(),
            text: v(),
        },
        BlobType { value: v() },
        BlobSize { value: v() },
        BlobEq {
            left: v(),
            right: v(),
        },
        PrincipalOf {
            kind: 0,
            values: vec![v(), v()],
        },
        RowProbe {
            relation: RELATION,
            row: v(),
            field: FIELD,
            reason: None,
        },
        MyRole {
            viewer: v(),
            reference: Some(v()),
        },
        RowSeek {
            relation: RELATION,
            index: SearchIndexId(0),
            values: vec![v(), v()],
            first: false,
        },
        Issue {
            rule: RuleId(0),
            event: v(),
            key: v(),
            owner: Some(v()),
        },
    ]
}

/// The numbers of the values that an operation holds, by its debug text.
fn held(operation: &Operation) -> Vec<u32> {
    let text = format!("{operation:?}");
    let after = text.split("ValueId(").skip(1);
    let numbers = after.map(|rest| rest.split(')').next().unwrap().parse().unwrap());
    numbers.filter(|&number| number < NESTED).collect()
}

#[test]
fn an_operation_visits_each_value_it_uses_once() {
    for mut operation in operations() {
        let mut expected = held(&operation);
        let mut visited = vec![];
        operation.visit_operands(|value| {
            visited.push(value.0);
            value.0 += 500;
        });
        expected.sort();
        visited.sort();
        assert_eq!(visited, expected, "{operation:?}");
        let moved: Vec<_> = expected.iter().map(|number| number + 500).collect();
        let mut held = held(&operation);
        held.sort();
        assert_eq!(held, moved, "{operation:?}");
    }
}
