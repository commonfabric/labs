//! Checks how the rows that a handler adds to a list are numbered, and what
//! their numbers reveal.

use super::{json::App, *};
use commonfabric_core_store::schema::outcome::{Disposition, Reason, ReasonClass};

const PUBLIC: &str = "Default<{ text: string }[], []>";
const PRIVATE: &str = r#"Confidential<Default<{ text: string }[], []>,
    readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }]>"#;

/// Runs `body`, in which `text` is private to Alice and `s.notes` has this
/// type. Returns the numbers of the new rows in the outcome for `viewer`, or
/// the outcome if it names none.
fn numbers(notes: &str, body: &str, sent: &str, viewer: &str) -> Result<Vec<u64>, Disposition> {
    let mut app = App::new(&format!(
        r#"
        import {{handler, pattern, type Confidential, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out: Default<string, "">; notes: {notes} }};
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            const add = (note: string) => {{ s.notes.push({{ text: note }}); }};
            {body}
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
        "#
    ));
    let private = Label {
        confidentiality: vec![vec![Atom::User("alice".into())]],
        ..Default::default()
    };
    let private = app.labels.intern(private).unwrap();
    let event = Datum::new(Value::Text(sent.into()), private);
    let (_, outcome) = app.outcome("load", Value::Record([(0, event)].into()), viewer);
    match outcome {
        Ok(Disposition::Committed { minted, .. }) => {
            let ids: BTreeSet<_> = minted.iter().map(|row| row.id).collect();
            assert_eq!(ids.len(), minted.len());
            let mut numbers: Vec<_> = minted.iter().map(|row| row.ordinal).collect();
            numbers.sort();
            Ok(numbers)
        }
        Ok(outcome) | Err(outcome) => Err(outcome),
    }
}

/// A gap in the numbers would tell that a private condition added a row. So
/// would the row itself in a public list.
#[test]
fn an_outcome_names_no_rows_after_a_private_condition() {
    let direct = r#"if (text === "yes") s.notes.push({ text: "a" }); s.notes.push({ text: "b" });"#;
    // The rows of the function come from two places.
    let called = r#"if (text === "yes") add("a"); add("b");"#;
    let split = r#"for (const part of text.split(",")) add(part); add("b");"#;
    let left = r#"for (const n of [1, 2, 3]) { if (n > text.length) break; add("a"); } add("b");"#;
    let returned = r#"add("a"); if (text === "yes") return; add("b");"#;
    for (body, sent, rows) in [
        (direct, "yes", 2),
        (direct, "no", 1),
        (called, "yes", 2),
        (called, "no", 1),
        (split, "a,b", 3),
        (left, "no", 3),
        (returned, "yes", 1),
        (returned, "no", 2),
    ] {
        let all: Vec<_> = (0..rows).collect();
        assert_eq!(
            numbers(PRIVATE, body, sent, "alice"),
            Ok(all),
            "{body} {sent}"
        );
        let refused = Disposition::Refused {
            reason: Reason::new(ReasonClass::Policy),
        };
        assert_eq!(
            numbers(PUBLIC, body, sent, "alice"),
            Err(refused),
            "{body} {sent}"
        );
        for list in [PRIVATE, PUBLIC] {
            let hidden = Err(Disposition::Undisclosed);
            assert_eq!(numbers(list, body, sent, "bob"), hidden, "{body} {sent}");
        }
    }
}

#[test]
fn every_push_to_a_list_has_its_own_number() {
    let push = |text: &str| format!(r#"s.notes.push({{ text: "{text}" }});"#);
    let [a, b, c] = ["a", "b", "c"].map(push);
    let body = format!(r#"if (s.out === "") {{ {a} {b} }} else {{ {c} }} {c} add("d");"#);
    assert_eq!(numbers(PUBLIC, &body, "yes", "bob"), Ok(vec![0, 1, 2, 3]));
}
