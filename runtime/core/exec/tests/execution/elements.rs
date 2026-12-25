//! Library operations that only choose and order the elements of a list. Each
//! element keeps its own label (LABEL-116), in the engine and in the reference.

use super::authorship::{author, differential};
use super::*;
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_verify::BootstrapLibraryOp::{self, *};

/// The texts that the cases use, each with its author. Only Carol may read `c`.
const TEXTS: [(&str, &str, Option<&str>); 5] = [
    ("b", "ada", None),
    ("c", "bob", Some("carol")),
    ("a", "eve", None),
    ("d", "dan", None),
    ("e", "fay", Some("carol")),
];

fn label(sender: Option<&str>, readers: impl IntoIterator<Item = &'static str>) -> Label {
    let mut readers: Vec<_> = readers.into_iter().collect();
    readers.sort();
    let clauses = readers
        .into_iter()
        .map(|name| vec![Atom::User(name.into())]);
    Label {
        integrity: sender.map(author).into_iter().collect(),
        confidentiality: clauses.collect(),
    }
}

/// Who may read the list itself, and who may read the positions.
#[derive(Clone, Copy, Default)]
struct Readers {
    list: Option<&'static str>,
    positions: Option<&'static str>,
}

const READERS: [Readers; 4] = [
    Readers {
        list: None,
        positions: None,
    },
    Readers {
        list: None,
        positions: Some("dave"),
    },
    Readers {
        list: Some("gus"),
        positions: None,
    },
    Readers {
        list: Some("gus"),
        positions: Some("dave"),
    },
];

fn text(labels: &mut LabelDictionary, name: &str) -> Datum {
    let (_, sender, reader) = TEXTS.into_iter().find(|text| text.0 == name).unwrap();
    let label = labels.intern(label(Some(sender), reader)).unwrap();
    Datum::new(Value::Text(name.into()), label)
}

/// Runs the operation on the list `b`, `c`, `a`, the positions, the items and,
/// for `concat`, the list once more.
fn run(
    op: BootstrapLibraryOp,
    positions: &[f64],
    items: &str,
    readers: Readers,
    labels: &mut LabelDictionary,
) -> Result<Datum, RunFault> {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let number = plan_type(&mut plan, TypeDef::Number);
    let list = plan_type(&mut plan, TypeDef::Array { element: string });
    let result = match op {
        ArrayAt => plan_type(&mut plan, TypeDef::Optional { value: string }),
        _ => list,
    };
    let three = ["b", "c", "a"].map(|name| text(labels, name));
    let private = labels.intern(label(None, readers.list)).unwrap();
    let three = Datum::new(Value::Array(three.to_vec()), private);
    let position = labels.intern(label(None, readers.positions)).unwrap();
    let mut arguments = vec![(list, three.clone())];
    arguments.extend(positions.iter().map(|&place| {
        let place = Value::Number(Number::new(place));
        (number, Datum::new(place, position.clone()))
    }));
    arguments.extend(
        items
            .chars()
            .map(|name| (string, text(labels, &name.to_string()))),
    );
    if op == ArrayConcat {
        arguments.push((list, three));
    }
    let (types, arguments): (Vec<_>, Vec<_>) = arguments.into_iter().unzip();
    let mut body = PureBody::new(types);
    let operation = Operation::Library {
        op: LibraryOpId(op as u32),
        arguments: (0..arguments.len() as u32).map(ValueId).collect(),
        regex: None,
    };
    let chosen = body.add(result, operation);
    let function = body.finish(&mut plan, result, chosen);
    differential(&plan, function, arguments, labels)
}

#[test]
fn an_operation_that_chooses_elements_keeps_the_label_of_each() {
    for (op, positions, items, expected) in [
        (ArrayConcat, &[][..], "", "bcabca"),
        (ArrayConcat, &[], "de", "bcadebca"),
        (ArrayWith, &[1.], "d", "bda"),
        (ArrayWith, &[-1.], "e", "bce"),
        (ArrayWith, &[f64::NAN], "d", "dca"),
        (ArrayToSpliced, &[], "", "bca"),
        (ArrayToSpliced, &[-1.], "", "bc"),
        (ArrayToSpliced, &[f64::NAN], "", ""),
        (ArrayToSpliced, &[5.], "", "bca"),
        (ArrayToSpliced, &[0., -3.], "", "bca"),
        (ArrayToSpliced, &[1., 9.], "", "b"),
        (ArrayToSpliced, &[1.], "", "b"),
        (ArrayToSpliced, &[0., 0.], "", "bca"),
        (ArrayToSpliced, &[1., 1.], "de", "bdea"),
        (ArrayToSorted, &[], "", "abc"),
    ] {
        for readers in READERS {
            let mut labels = LabelDictionary::new();
            let list = run(op, positions, items, readers, &mut labels).unwrap();
            let Value::Array(found) = &*list.value else {
                panic!("{op:?}: expected a list")
            };
            let names = expected.chars().map(|name| name.to_string());
            let wanted: Vec<_> = names.map(|name| text(&mut labels, &name)).collect();
            assert_eq!(*found, wanted, "{op:?} {positions:?}");
            // The order says something about each text that the sort read, and the
            // choice something about each position.
            let chosen = match op {
                ArrayToSorted => Some("carol"),
                _ => readers.positions.filter(|_| !positions.is_empty()),
            };
            let expected = readers.list.into_iter().chain(chosen);
            let expected = labels.intern(label(None, expected)).unwrap();
            assert_eq!(list.label, expected, "{op:?} {positions:?}");
        }
    }
}

#[test]
fn an_element_read_by_its_position_keeps_its_author() {
    for (place, expected) in [
        (0., Some("b")),
        (1.9, Some("c")),
        (-1., Some("a")),
        (f64::NAN, Some("b")),
        (3., None),
        (-4., None),
    ] {
        for readers in READERS {
            let mut labels = LabelDictionary::new();
            let found = run(ArrayAt, &[place], "", readers, &mut labels).unwrap();
            // Fewer people may be able to read the position or the list than the
            // text.
            let position = readers.list.into_iter().chain(readers.positions);
            let position = labels.intern(label(None, position)).unwrap();
            let expected = match expected.map(|name| text(&mut labels, name)) {
                Some(mut text) => {
                    text.label = labels.observe(&text.label, &position).unwrap();
                    text
                }
                None => Datum::new(Value::Undefined, position),
            };
            assert_eq!(found, expected, "{place}");
        }
    }
}

#[test]
fn a_list_that_the_function_changes_keeps_the_labels_of_its_elements() {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let list = plan_type(&mut plan, TypeDef::Array { element: string });
    let mut body = PureBody::new(vec![string, string]);
    let elements = vec![ValueId(0)];
    let array = body.add(list, Operation::ArrayNew { elements });
    let value = ValueId(1);
    body.add(INT, Operation::ArrayPush { array, value });
    // The same list is the receiver and an argument.
    let twice = body.add(
        list,
        Operation::Library {
            op: LibraryOpId(ArrayConcat as u32),
            arguments: vec![array, array],
            regex: None,
        },
    );
    let function = body.finish(&mut plan, list, twice);
    let mut labels = LabelDictionary::new();
    let arguments = ["b", "a"].map(|name| text(&mut labels, name));
    let found = differential(&plan, function, arguments.to_vec(), &mut labels).unwrap();
    let Value::Array(found) = &*found.value else {
        panic!("Expected a list")
    };
    assert_eq!(*found, [&arguments[..], &arguments[..]].concat());
}

#[test]
fn a_sort_of_numbers_gives_back_the_same_numbers_with_their_authors() {
    let mut plan = fixture();
    let number = plan_type(&mut plan, TypeDef::Number);
    let list = plan_type(&mut plan, TypeDef::Array { element: number });
    let mut body = PureBody::new(vec![list]);
    let sorted = body.add(
        list,
        Operation::Library {
            op: LibraryOpId(ArrayToSorted as u32),
            arguments: vec![ValueId(0)],
            regex: None,
        },
    );
    let function = body.finish(&mut plan, list, sorted);
    let mut labels = LabelDictionary::new();
    let numbers = [10., 9., f64::NAN, -0., 0.].map(|n| {
        let author = labels.intern(label(Some(&format!("author of {n:?}")), None));
        Datum::new(Value::Number(Number::new(n)), author.unwrap())
    });
    let given = Datum::new(Value::Array(numbers.to_vec()), labels.public());
    let found = differential(&plan, function, vec![given], &mut labels).unwrap();
    let Value::Array(found) = &*found.value else {
        panic!("Expected a list")
    };
    // `toSorted` compares the texts of the numbers: 0, 0, 10, 9, NaN.
    assert_eq!(*found, [3, 4, 0, 1, 2].map(|i| numbers[i].clone()));
}

#[test]
fn a_sort_whose_comparison_captures_a_value_moves_elements_with_their_authors() {
    let mut plan = fixture();
    let number = plan_type(&mut plan, TypeDef::Number);
    let list = plan_type(&mut plan, TypeDef::Array { element: number });
    let start = Literal::Number {
        value: Number::new(0.),
    };
    let start = plan_constant(&mut plan, number, start);
    let subtract = |left, right| Operation::NumberArithmetic {
        op: Arithmetic::Subtract,
        left,
        right,
    };
    let mut body = PureBody::new(vec![number; 3]);
    let last = body.add(number, subtract(ValueId(1), ValueId(2)));
    let order = body.add(number, subtract(last, ValueId(0)));
    let compare = body.finish(&mut plan, number, order);
    let mut body = PureBody::new(vec![list, number]);
    let start = body.constant(number, start);
    let copy = Operation::ArraySlice {
        array: ValueId(0),
        start,
        end: None,
    };
    let array = body.add(list, copy);
    let sort = Operation::ArraySort {
        array,
        compare,
        captures: vec![ValueId(1)],
    };
    let sorted = body.add(list, sort);
    let function = body.finish(&mut plan, list, sorted);
    plan.functions[function.0 as usize].calls.insert(compare);
    let mut labels = LabelDictionary::new();
    let mut value = |n: f64, readers| {
        let author = labels.intern(label(Some(&format!("author of {n:?}")), readers));
        Datum::new(Value::Number(Number::new(n)), author.unwrap())
    };
    let numbers = [2., 5., 1., 4., 3.].map(|n| value(n, None));
    let captured = value(0.5, Some("carol"));
    let given = Datum::new(Value::Array(numbers.to_vec()), labels.public());
    let arguments = vec![given, captured];
    let found = differential(&plan, function, arguments, &mut labels).unwrap();
    let Value::Array(found) = &*found.value else {
        panic!("Expected a list")
    };
    assert_eq!(found.len(), numbers.len());
    for number in &numbers {
        assert!(found.contains(number), "{number:?}");
    }
}

#[test]
fn a_replacement_outside_the_list_faults() {
    let mut labels = LabelDictionary::new();
    for place in [3., -4., f64::INFINITY] {
        let result = run(ArrayWith, &[place], "d", Readers::default(), &mut labels);
        assert_eq!(result, Err(RunFault::Range), "{place}");
    }
}

/// A join keeps a certificate only if both sides have it, so a step that left
/// out its join with a public operand would keep one that it has to drop.
#[test]
fn a_result_keeps_a_certificate_only_if_every_operand_and_the_branch_have_it() {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let number = plan_type(&mut plan, TypeDef::Number);
    let output = record_type(&mut plan, &[number; 3]);
    let add = |left, right| Operation::NumberArithmetic {
        op: Arithmetic::Add,
        left,
        right,
    };
    let mut body = PureBody::new(vec![boolean, number, number]);
    let both = body.add(number, add(ValueId(1), ValueId(1)));
    let mixed = body.add(number, add(ValueId(1), ValueId(2)));
    let arm = || {
        Box::new(Arm {
            arguments: vec![ValueId(1)],
            body: Block {
                parameters: vec![number],
                result: Some(number),
                instructions: vec![instruction(Some(number), add(ValueId(0), ValueId(0)))],
                exit: Exit::Yield {
                    value: Some(ValueId(1)),
                },
            },
        })
    };
    let choice = Operation::If {
        condition: ValueId(0),
        yes: arm(),
        no: arm(),
    };
    let chosen = body.add(number, choice);
    let result = body.record(output, &[both, mixed, chosen]);
    let function = body.finish(&mut plan, output, result);

    let mut labels = LabelDictionary::new();
    let certificate = IntegrityAtom::PolicyCertified {
        policy_id: "p".into(),
        enforcer: None,
    };
    let certified = Label {
        integrity: vec![certificate.clone()],
        ..label(None, ["alice"])
    };
    let certified = labels.intern(certified).unwrap();
    let private = labels.intern(label(None, ["bob"])).unwrap();
    let number = |n| Value::Number(Number::new(n));
    // The second run uses the joins that the first one stored.
    for _ in 0..2 {
        let arguments = vec![
            Datum::new(Value::Bool(true), private.clone()),
            Datum::new(number(1.), certified.clone()),
            Datum::new(number(2.), labels.public()),
        ];
        let found = differential(&plan, function, arguments, &mut labels).unwrap();
        let Value::Record(fields) = &*found.value else {
            panic!("expected a record")
        };
        let of = |field| labels.resolve(&fields[&field].label).unwrap();
        assert_eq!(of(0).integrity(), [certificate.clone()]);
        assert!(of(1).integrity().is_empty());
        assert!(of(2).integrity().is_empty());
        let readers = |names: &[&'static str]| label(None, names.iter().copied()).confidentiality;
        assert_eq!(of(1).confidentiality(), readers(&["alice"]));
        assert_eq!(of(2).confidentiality(), readers(&["alice", "bob"]));
    }
}

#[test]
fn a_shared_constant_or_answer_has_the_label_of_each_use() {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let number = plan_type(&mut plan, TypeDef::Number);
    let output = record_type(&mut plan, &[number, boolean, number, number, boolean]);
    let five = Literal::Number {
        value: Number::new(5.),
    };
    let five = plan_constant(&mut plan, number, five);
    let mut body = PureBody::new(vec![boolean, boolean]);
    let before = body.constant(number, five);
    let first = body.add(boolean, Operation::Not { value: ValueId(1) });
    let arm = || {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                result: Some(number),
                instructions: vec![instruction(
                    Some(number),
                    Operation::Constant { constant: five },
                )],
                exit: Exit::Yield {
                    value: Some(ValueId(0)),
                },
            },
        })
    };
    let choice = Operation::If {
        condition: ValueId(0),
        yes: arm(),
        no: arm(),
    };
    let inner = body.add(number, choice);
    let after = body.constant(number, five);
    let again = body.add(boolean, Operation::Not { value: ValueId(1) });
    let result = body.record(output, &[before, first, inner, after, again]);
    let function = body.finish(&mut plan, output, result);

    let mut labels = LabelDictionary::new();
    let private = labels.intern(label(None, ["bob"])).unwrap();
    let public = labels.public();
    let arguments = vec![
        Datum::new(Value::Bool(true), private.clone()),
        Datum::new(Value::Bool(false), public.clone()),
    ];
    let found = differential(&plan, function, arguments, &mut labels).unwrap();
    let Value::Record(fields) = &*found.value else {
        panic!("expected a record")
    };
    let found: Vec<_> = fields.values().map(|field| field.label.clone()).collect();
    // The branch on Bob's value also labels what the function does after it.
    let expected = [
        public.clone(),
        public,
        private.clone(),
        private.clone(),
        private,
    ];
    assert_eq!(found, expected);
}
