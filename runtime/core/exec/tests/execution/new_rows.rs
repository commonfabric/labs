//! Checks how the rows that a handler adds to a list are numbered, and what
//! their numbers reveal.

use super::{json::App, *};
use commonfabric_core_store::schema::outcome::Disposition;

/// Runs `body`, in which `text` is private to Alice. Returns the numbers of the
/// new rows in the outcome for `viewer`, or none if it tells nothing.
fn numbers(body: &str, sent: &str, viewer: &str) -> Option<Vec<u64>> {
    let mut app = App::new(&format!(
        r#"
        import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out: Default<string, "">; notes: Default<{{ text: string }}[], []> }};
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            const add = (note: string) => {{ s.notes.push({{ text: note }}); }};
            {body}
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, count: s.notes.length, load: load(s)}}));
        "#
    ));
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        ..Default::default()
    };
    let private = app.labels.intern(private).unwrap();
    let event = Datum::new(Value::Text(sent.into()), private);
    let (run, outcome) = app.outcome("load", Value::Record([(0, event)].into()), viewer);
    assert!(run.result.is_ok(), "{:?}", run.result);
    match outcome {
        Ok(Disposition::Committed { minted, .. }) => {
            let ids: BTreeSet<_> = minted.iter().map(|row| row.id).collect();
            assert_eq!(ids.len(), minted.len());
            let mut numbers: Vec<_> = minted.iter().map(|row| row.ordinal).collect();
            numbers.sort();
            Some(numbers)
        }
        Ok(Disposition::Undisclosed) => None,
        outcome => panic!("{outcome:?}"),
    }
}

/// A gap in the numbers would tell that a private condition added a row.
#[test]
fn an_outcome_names_no_rows_after_a_private_condition() {
    let direct = r#"if (text === "yes") s.notes.push({ text: "a" }); s.notes.push({ text: "b" });"#;
    for (body, sent, rows) in [
        (direct, "yes", 2),
        (direct, "no", 1),
        // The rows of the function come from two places.
        (r#"if (text === "yes") add("a"); add("b");"#, "yes", 2),
        (r#"if (text === "yes") add("a"); add("b");"#, "no", 1),
        (
            r#"for (const part of text.split(",")) add(part); add("b");"#,
            "a,b",
            3,
        ),
        (
            r#"for (const n of [1, 2, 3]) { if (n > text.length) break; add("a"); } add("b");"#,
            "no",
            3,
        ),
        (
            r#"add("a"); if (text === "yes") return; add("b");"#,
            "yes",
            1,
        ),
        (
            r#"add("a"); if (text === "yes") return; add("b");"#,
            "no",
            2,
        ),
    ] {
        let all: Vec<_> = (0..rows).collect();
        assert_eq!(numbers(body, sent, "alice"), Some(all), "{body} {sent}");
        assert_eq!(numbers(body, sent, "bob"), None, "{body} {sent}");
    }
    // Without a condition the rows are no secret, only the text is.
    let body = r#"add(text); add("b");"#;
    assert_eq!(numbers(body, "yes", "bob"), Some(vec![0, 1]));
}

#[test]
fn every_push_to_a_list_has_its_own_number() {
    let push = |text: &str| format!(r#"s.notes.push({{ text: "{text}" }});"#);
    let [a, b, c] = ["a", "b", "c"].map(push);
    let body = format!(r#"if (s.out === "") {{ {a} {b} }} else {{ {c} }} {c} add("d");"#);
    assert_eq!(numbers(&body, "yes", "bob"), Some(vec![0, 1, 2, 3]));
}
