//! Library operations that only choose and order the elements of a list. Each
//! element keeps its own label (LABEL-116), in the engine and in the reference.

use super::authorship::{author, differential};
use super::*;
use commonfabric_core_verify::BootstrapLibraryOp::{self, *};

/// The texts that the cases use, each with its author. Only Carol may read `c`.
const TEXTS: [(&str, &str, Option<&str>); 5] = [
    ("b", "ada", None),
    ("c", "bob", Some("carol")),
    ("a", "eve", None),
    ("d", "dan", None),
    ("e", "fay", Some("carol")),
];

fn label(sender: Option<&str>, reader: Option<&str>) -> Label {
    let reader = reader.map(|name| vec![Atom::User(name.into())]);
    Label {
        integrity: sender.map(author).into_iter().collect(),
        confidentiality: reader.into_iter().collect(),
    }
}

fn text(labels: &mut LabelDictionary, name: &str) -> Datum {
    let (_, sender, reader) = TEXTS.into_iter().find(|text| text.0 == name).unwrap();
    let label = labels.intern(label(Some(sender), reader)).unwrap();
    Datum::new(Value::Text(name.into()), label)
}

/// Runs the operation on the list `b`, `c`, `a`, the positions, the items and,
/// for `concat`, the list once more. `reader` may read the positions.
fn run(
    op: BootstrapLibraryOp,
    positions: &[f64],
    items: &str,
    reader: Option<&str>,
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
    let three = Datum::new(Value::Array(three.to_vec()), labels.public());
    let position = labels.intern(label(None, reader)).unwrap();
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
        (ArrayToSpliced, &[1.], "", "b"),
        (ArrayToSpliced, &[0., 0.], "", "bca"),
        (ArrayToSpliced, &[1., 1.], "de", "bdea"),
        (ArrayToSorted, &[], "", "abc"),
    ] {
        for reader in [None, Some("dave")] {
            let mut labels = LabelDictionary::new();
            let list = run(op, positions, items, reader, &mut labels).unwrap();
            let Value::Array(found) = &*list.value else {
                panic!("{op:?}: expected a list")
            };
            let names = expected.chars().map(|name| name.to_string());
            let wanted: Vec<_> = names.map(|name| text(&mut labels, &name)).collect();
            assert_eq!(*found, wanted, "{op:?} {positions:?}");
            // The order says something about each text that the sort read, and the
            // choice something about each position.
            let reader = match op {
                ArrayToSorted => Some("carol"),
                _ => reader.filter(|_| !positions.is_empty()),
            };
            let expected = labels.intern(label(None, reader)).unwrap();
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
        for reader in [None, Some("dave")] {
            let mut labels = LabelDictionary::new();
            let found = run(ArrayAt, &[place], "", reader, &mut labels).unwrap();
            // Who may read the position may be fewer than who may read the text.
            let position = labels.intern(label(None, reader)).unwrap();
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
fn a_replacement_outside_the_list_faults() {
    let mut labels = LabelDictionary::new();
    for place in [3., -4., f64::INFINITY] {
        let result = run(ArrayWith, &[place], "d", None, &mut labels);
        assert_eq!(result, Err(RunFault::Range), "{place}");
    }
}
