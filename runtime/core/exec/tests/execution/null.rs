//! Runs each operator on a value, a `null` and an absent value (LANG-96).

use super::json::App;
use super::*;

#[path = "../../../compiler/tests/fixtures/null.rs"]
mod sources;
use sources::*;

/// Runs a handler that binds `x` from the event's text and writes the result
/// of `body`. Returns the text for "a", an empty text, `null` and absence.
#[track_caller]
fn results(body: &str) -> [Value; 4] {
    let mut app = App::new(&operator(body));
    ["a", "", "null", "absent"].map(|text| {
        let run = app.load(text);
        assert!(run.result.is_ok(), "{body} {text}: {:?}", run.result);
        app.written(&run, "out")
    })
}

#[test]
fn null_and_absence_stay_apart_in_every_operator() {
    for (body, expected) in OPERATORS {
        let expected = expected.map(|text| Value::Text(text.into()));
        assert_eq!(results(body), expected, "{body}");
    }
}

#[test]
fn a_constant_has_the_declared_type_that_includes_null() {
    for (body, expected) in [
        (
            "const x: Color | null = 'green'; s.out = color(x);",
            "green",
        ),
        ("const x: Color | null = null; s.out = color(x);", "null"),
        (
            "const x: Color | null = text === 'a' ? 'green' : null; const y: Color | null = x; s.out = color(y);",
            "green",
        ),
        (
            "const x: Color | null | undefined = undefined; s.out = color(x) + color(x ?? 'green');",
            "absentgreen",
        ),
        (
            "const x: Shape | null = { kind: 'a', n: 2 }; s.out = shape(x);",
            "2",
        ),
        (
            "const x: Shape | null = text === 'a' ? { kind: 'b', t: 'c' } : null; s.out = shape(x);",
            "c",
        ),
        (
            "const x: Card | null = { color: 'green', shape: null }; s.out = x === null ? 'none' : color(x.color) + shape(x.shape);",
            "greennone",
        ),
    ] {
        let mut app = App::new(&format!(
            r#"
            import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
            type State = {{ out: Default<string, ""> }};
            type Color = "green" | "yellow";
            type Shape = {{ kind: "a"; n: number }} | {{ kind: "b"; t: string }};
            type Card = {{ color: Color | null; shape: Shape | null }};
            function color(x: Color | null | undefined): string {{
                return x === undefined ? "absent" : x === null ? "null" : x;
            }}
            function shape(x: Shape | null): string {{
                return x === null ? "none" : x.kind === "a" ? String(x.n) : x.t;
            }}
            const load = handler<{{text: string}}, State>(({{text}}, s) => {{ {body} }});
            export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
            "#
        ));
        let run = app.load("a");
        assert!(run.result.is_ok(), "{body}: {:?}", run.result);
        assert_eq!(
            app.written(&run, "out"),
            Value::Text(expected.into()),
            "{body}"
        );
    }
}

#[test]
fn a_choice_between_null_and_a_value_carries_the_label_of_its_reason() {
    for body in CHOICES {
        let mut app = App::new(&choice(body));
        let private = app
            .labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                ..Default::default()
            })
            .unwrap();
        let public = app.labels.public();
        let raw = app.field("raw");
        for stored in ["", "x"] {
            let row = app.world.rows.get_mut(&app.row).unwrap();
            let secret = Datum::new(Value::Text(stored.into()), private.clone());
            row.fields.insert(raw, secret);
            // `out` is public, so the choice cannot be written there.
            let (run, _) = app.send("load", Value::Record(BTreeMap::new()), "alice");
            let refused = run.result.unwrap_err();
            assert!(
                matches!(refused.fault, RunFault::WriteRefused(_)),
                "{body}: {refused:?}"
            );
            assert_eq!(refused.label, private, "{body}: {stored:?}");
            // The same choice on a public text can be written.
            let (run, _) = app.send("clear", Value::Record(BTreeMap::new()), "alice");
            let written = app.stored(&run, "out");
            assert_eq!(written.label, public, "{body}: {stored:?}");
        }
    }
}

/// Whether a handler finds a row depends on the value that it looks for, also
/// where the column can hold `null` and the value lies in a union (LABEL-117).
#[test]
fn a_lookup_by_a_private_value_tells_nobody_whether_it_found_a_row() {
    for column in ["string", "string | null"] {
        for test in ["find(FOUND) === undefined", "filter(FOUND).length === 0"] {
            let test = test.replace("FOUND", "(r) => r.tag === key");
            let source = r#"
                import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
                type State = { raw: Default<string, "">; out: Default<string, "">; rows: { tag: COLUMN }[] };
                const load = handler<void, State>((_, s) => {
                    const key = s.raw;
                    s.out = s.rows.TEST ? "none" : "some";
                });
                export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
            "#;
            let source = source.replace("COLUMN", column).replace("TEST", &test);
            let mut app = App::new(&source);
            let functions = app.plan().functions.iter();
            let mut operations = functions.flat_map(|f| &f.body.instructions);
            assert!(
                operations.any(|i| matches!(i.operation, Operation::RowSeek { .. })),
                "{column}: {test} uses the index"
            );
            let private = Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                ..Default::default()
            };
            let private = app.labels.intern(private).unwrap();
            let raw = app.field("raw");
            for (label, refused) in [(app.labels.public(), false), (private, true)] {
                let row = app.world.rows.get_mut(&app.row).unwrap();
                row.fields.insert(raw, Datum::new(json::text("x"), label));
                // `out` is public, so what a private value decides cannot be
                // written there.
                let (run, _) = app.send("load", Value::Record(BTreeMap::new()), "alice");
                match run.result {
                    Err(fault) if refused => {
                        assert!(
                            matches!(fault.fault, RunFault::WriteRefused(_)),
                            "{fault:?}"
                        );
                    }
                    Ok(_) if !refused => {}
                    result => panic!("{column}: {test}, private: {refused}, {result:?}"),
                }
            }
        }
    }
}

#[test]
fn both_executors_agree_on_null() {
    for body in PARSED {
        let mut app = App::new(&parsed(body));
        for text in [
            "a",
            "",
            "null",
            "absent",
            r#"{"a":null}"#,
            r#"{"a":"b"}"#,
            r#"{"a":1}"#,
        ] {
            assert!(!app.compare_executors(text).is_empty(), "{body}");
        }
    }
}
