//! Checks which values operations and blocks use.

use super::*;

/// Values from here on belong to a nested block.
const NESTED: u32 = 1000;

fn block() -> Block {
    Block {
        parameters: vec![],
        result: None,
        instructions: vec![Instruction {
            result: None,
            operation: Operation::Not {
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
        Operation::Constant {
            constant: ConstantId(0),
        },
        Operation::Not { value: v() },
        Operation::BoolEq {
            left: v(),
            right: v(),
        },
        Operation::NumberArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
        },
        Operation::IntArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
        },
        Operation::DecimalArithmetic {
            op: Arithmetic::Add,
            left: v(),
            right: v(),
            scale: 0,
            rounding: None,
        },
        Operation::NumberCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        Operation::IntCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        Operation::DecimalCompare {
            op: Comparison::Equal,
            left: v(),
            right: v(),
        },
        Operation::NumberNegate { value: v() },
        Operation::IntNegate { value: v() },
        Operation::DecimalNegate { value: v() },
        Operation::Convert {
            from: NumericType::Int,
            to: NumericType::Int,
            value: v(),
            loss: ConversionLoss::Fault,
        },
        Operation::Library {
            op: LibraryOpId(0),
            arguments: vec![v(), v()],
            regex: None,
        },
        Operation::RecordNew {
            fields: vec![RecordEntry {
                field: 0,
                value: v(),
            }],
        },
        Operation::RecordGet {
            record: v(),
            field: 0,
        },
        Operation::RecordWith {
            record: v(),
            fields: vec![RecordEntry {
                field: 0,
                value: v(),
            }],
        },
        Operation::OptionalNone,
        Operation::OptionalSome { value: v() },
        Operation::OptionalIsSome { value: v() },
        Operation::OptionalGet { value: v() },
        Operation::UnionNew { tag: 0, value: v() },
        Operation::UnionTag { value: v() },
        Operation::UnionGet { union: v(), tag: 0 },
        Operation::EnumEq {
            left: v(),
            right: v(),
        },
        Operation::ArrayNew {
            elements: vec![v(), v()],
        },
        Operation::ArrayLen { array: v() },
        Operation::ArrayGet {
            array: v(),
            index: v(),
            out_of_range: OutOfRange::Fault,
        },
        Operation::ArrayPush {
            array: v(),
            value: v(),
        },
        Operation::ArraySet {
            array: v(),
            index: v(),
            value: v(),
        },
        Operation::ArraySlice {
            array: v(),
            start: v(),
            end: Some(v()),
        },
        Operation::ArrayConcat {
            arrays: vec![v(), v()],
        },
        Operation::MapNew {
            entries: vec![MapEntry {
                key: v(),
                value: v(),
            }],
        },
        Operation::MapGet { map: v(), key: v() },
        Operation::MapSet {
            map: v(),
            key: v(),
            value: v(),
        },
        Operation::MapHas { map: v(), key: v() },
        Operation::MapDelete { map: v(), key: v() },
        Operation::MapSize { map: v() },
        Operation::MapEntries { map: v() },
        Operation::SetNew {
            values: vec![v(), v()],
        },
        Operation::SetAdd {
            set: v(),
            value: v(),
        },
        Operation::SetHas {
            set: v(),
            value: v(),
        },
        Operation::SetDelete {
            set: v(),
            value: v(),
        },
        Operation::SetSize { set: v() },
        Operation::SetValues { set: v() },
        Operation::RefEq {
            left: v(),
            right: v(),
        },
        Operation::RowGet {
            row: v(),
            field: FIELD,
        },
        Operation::RowExists { row: v() },
        Operation::FieldGet { reference: v() },
        Operation::Query {
            query: QUERY,
            arguments: vec![v(), v()],
            cardinality: Cardinality::Many,
        },
        Operation::RowCreate {
            relation: RELATION,
            site: SITE,
            record: v(),
        },
        Operation::RowSet {
            row: v(),
            field: FIELD,
            value: v(),
        },
        Operation::RowRemove { row: v() },
        Operation::FieldSet {
            reference: v(),
            value: v(),
        },
        Operation::CollectionAppend {
            collection: v(),
            value: v(),
        },
        Operation::CollectionInsert {
            collection: v(),
            value: v(),
            before: v(),
        },
        Operation::CollectionMove {
            collection: v(),
            occurrence: v(),
            before: Some(v()),
        },
        Operation::CollectionRemove {
            collection: v(),
            occurrence: v(),
        },
        Operation::InstanceCreate {
            sub_plan: SubPlanUseId(0),
            bindings: [(InputId(0), v())].into(),
        },
        Operation::PatternRef {
            sub_plan: SubPlanUseId(0),
        },
        Operation::PatternBind {
            reference: v(),
            bindings: [(InputId(0), v())].into(),
        },
        Operation::InstanceCreateRef {
            sub_plan: SubPlanUseId(0),
            reference: v(),
            bindings: [(InputId(0), v())].into(),
        },
        Operation::LabelMeets {
            value: v(),
            requirement: POLICY,
        },
        Operation::ReasonOf {
            input: ParameterId(0),
        },
        Operation::Send {
            handler: HANDLER,
            event: v(),
        },
        Operation::Enqueue {
            effect: EFFECT,
            request: v(),
        },
        Operation::Space {
            action: SpaceAction::Take,
            subject: Some(v()),
        },
        Operation::SendMember {
            member: v(),
            interface: InterfaceId(0),
            verb: VerbId(0),
            event: v(),
        },
        Operation::SendVerb {
            reference: v(),
            event: v(),
        },
        Operation::Context {
            value: ContextValue::Time,
        },
        Operation::LocalGet { local: LocalId(0) },
        Operation::LocalSet {
            local: LocalId(0),
            value: v(),
        },
        Operation::Block {
            arm: Box::new(arm(v())),
        },
        Operation::If {
            condition: v(),
            yes: Box::new(arm(v())),
            no: Box::new(arm(v())),
        },
        Operation::Switch {
            value: v(),
            arms: [(0, arm(v()))].into(),
            default: Some(Box::new(arm(v()))),
        },
        Operation::Loop {
            initial: vec![v(), v()],
            body: Box::new(block()),
        },
        Operation::Call {
            function: FunctionId(0),
            arguments: vec![v(), v()],
        },
        Operation::ToVector { numbers: v() },
        Operation::Distance {
            left: v(),
            right: v(),
            metric: Metric::Cosine,
        },
        Operation::TextSearch {
            query: QUERY,
            arguments: vec![v(), v()],
        },
        Operation::Nearest {
            query: QUERY,
            arguments: vec![v(), v()],
        },
        Operation::Copy { value: v() },
        Operation::QueryRef {
            reference: v(),
            arguments: vec![v(), v()],
            cardinality: Cardinality::Many,
        },
        Operation::ArrayPop { array: v() },
        Operation::ArrayShift { array: v() },
        Operation::ArraySplice {
            array: v(),
            start: v(),
            delete: v(),
            insert: vec![v(), v()],
        },
        Operation::ArrayReverse { array: v() },
        Operation::ArrayFill {
            array: v(),
            value: v(),
            start: v(),
            end: Some(v()),
        },
        Operation::ArraySort {
            array: v(),
            compare: FunctionId(0),
            captures: vec![v(), v()],
        },
        Operation::MapClear { map: v() },
        Operation::SetClear { set: v() },
        Operation::CollectionRead { collection: v() },
        Operation::OutputRead {
            output: v(),
            cardinality: Cardinality::Many,
        },
        Operation::ReasonIs {
            value: v(),
            reason: UnavailableReason::Pending,
        },
        Operation::CollectionPointRead {
            collection: v(),
            reference: v(),
        },
        Operation::Null,
        Operation::ContextNumber { value: v() },
        Operation::RequireIntegrity {
            value: v(),
            meets: v(),
        },
        Operation::SearchRanks {
            keys: v(),
            target: v(),
            spec: SearchSpec::Vector {
                metric: Metric::Cosine,
            },
        },
        Operation::RowScan { relation: RELATION },
        Operation::RowResolve {
            relation: RELATION,
            row: v(),
        },
        Operation::RowMoveAfter {
            row: v(),
            previous: v(),
        },
        Operation::Embedding {
            sink: "embed".into(),
            text: v(),
        },
        Operation::BlobType { value: v() },
        Operation::BlobSize { value: v() },
        Operation::BlobEq {
            left: v(),
            right: v(),
        },
        Operation::PrincipalOf {
            kind: 0,
            values: vec![v(), v()],
        },
        Operation::RowProbe {
            relation: RELATION,
            row: v(),
            field: FIELD,
            reason: None,
        },
        Operation::MyRole {
            viewer: v(),
            reference: Some(v()),
        },
        Operation::RowSeek {
            relation: RELATION,
            index: SearchIndexId(0),
            values: vec![v(), v()],
            first: false,
        },
        Operation::Issue {
            rule: RuleId(0),
            event: v(),
            key: v(),
            owner: Some(v()),
        },
        Operation::Request {
            rule: RuleId(0),
            arguments: vec![v(), v()],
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

fn values(numbers: &[u32]) -> Vec<ValueId> {
    numbers.iter().copied().map(ValueId).collect()
}

/// A block that computes with its first value and hands on nothing.
fn uses_first() -> Block {
    let first = Operation::Not { value: ValueId(0) };
    ends(vec![first], Exit::Yield { value: None })
}

fn ends(operations: Vec<Operation>, exit: Exit) -> Block {
    let instruction = |operation| Instruction {
        result: None,
        operation,
    };
    Block {
        instructions: operations.into_iter().map(instruction).collect(),
        exit,
        ..block()
    }
}

#[test]
fn a_block_uses_no_value_that_a_nested_block_ignores() {
    let arm = |arguments| Arm {
        arguments: values(arguments),
        body: uses_first(),
    };
    let condition = ValueId(1);
    let cases = [
        (
            Operation::Block {
                arm: Box::new(arm(&[10, 11])),
            },
            vec![10],
        ),
        (
            Operation::If {
                condition,
                yes: Box::new(arm(&[10, 11])),
                no: Box::new(arm(&[12, 13])),
            },
            vec![1, 10, 12],
        ),
        (
            Operation::Switch {
                value: condition,
                arms: [(0, arm(&[10, 11]))].into(),
                default: Some(Box::new(arm(&[12, 13]))),
            },
            vec![1, 10, 12],
        ),
        (
            Operation::Loop {
                initial: values(&[10, 11]),
                body: Box::new(uses_first()),
            },
            vec![10],
        ),
        (
            Operation::BoolEq {
                left: ValueId(2),
                right: ValueId(3),
            },
            vec![2, 3],
        ),
    ];
    for (operation, used) in cases {
        let block = ends(vec![operation], Exit::Yield { value: None });
        assert_eq!(block.used_values(), values(&used).into_iter().collect());
    }
}

#[test]
fn a_block_uses_the_values_that_it_ends_with() {
    let branch = |arguments| Branch {
        depth: 0,
        kind: BranchKind::Leave,
        arguments: values(arguments),
    };
    let cases = [
        (
            Exit::Yield {
                value: Some(ValueId(1)),
            },
            vec![1],
        ),
        (
            Exit::Return {
                value: Some(ValueId(1)),
            },
            vec![1],
        ),
        (Exit::Fault { reason: ValueId(1) }, vec![1]),
        (
            Exit::Branch {
                target: branch(&[1, 2]),
            },
            vec![1, 2],
        ),
        (
            Exit::BranchIf {
                condition: ValueId(1),
                yes: branch(&[2]),
                no: branch(&[3]),
            },
            vec![1, 2, 3],
        ),
        (Exit::InvalidValue, vec![]),
    ];
    for (exit, used) in cases {
        let block = ends(vec![], exit);
        assert_eq!(block.used_values(), values(&used).into_iter().collect());
    }
}
