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
