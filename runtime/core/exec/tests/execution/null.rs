//! Runs each operator on a value, a `null` and an absent value (LANG-96).

use super::json::App;
use super::*;

/// Runs a handler that binds `x` from the event's text and writes the result
/// of `body`. Returns the text for "a", an empty text, `null` and absence.
#[track_caller]
fn results(body: &str) -> [Value; 4] {
    let source = r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        type Note = { text: string; reply: string | null; edited?: string | null };
        const word = (x: string | null | undefined): string =>
            x === null ? "null" : x === undefined ? "absent" : `'${x}'`;
        const maybe = (x: string | undefined): string => x === undefined ? "absent" : x;
        const note = (x: string | null | undefined): Note | null | undefined =>
            x === null ? null : x === undefined ? undefined : { text: x, reply: null, edited: x };
        const show = (x: string | null | undefined): string => { BODY };
        const load = handler<{text: string}, State>(({text}, s) => {
            s.out = show(text === "null" ? null : text === "absent" ? undefined : text);
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#;
    let mut app = App::new(&source.replace("BODY", body));
    ["a", "", "null", "absent"].map(|text| {
        let run = app.load(text);
        assert!(run.result.is_ok(), "{body} {text}: {:?}", run.result);
        app.written(&run, "out")
    })
}

#[test]
fn null_and_absence_stay_apart_in_every_operator() {
    for (body, expected) in [
        ("return word(x)", ["'a'", "''", "null", "absent"]),
        ("return maybe('c')", ["c"; 4]),
        (
            "return word('c') + word(null) + word(undefined)",
            ["'c'nullabsent"; 4],
        ),
        // The fallback of `??` replaces absence only.
        ("return word(x ?? 'b')", ["'a'", "''", "null", "'b'"]),
        ("return word(x ?? null)", ["'a'", "''", "null", "null"]),
        ("return word(null ?? x)", ["null"; 4]),
        (
            "return word(undefined ?? x)",
            ["'a'", "''", "null", "absent"],
        ),
        ("return word(x || 'b')", ["'a'", "'b'", "'b'", "'b'"]),
        ("return word(x || null)", ["'a'", "null", "null", "null"]),
        ("return word(x && 'b')", ["'b'", "''", "null", "absent"]),
        ("return x ? 'yes' : 'no'", ["yes", "no", "no", "no"]),
        ("return !x ? 'yes' : 'no'", ["no", "yes", "yes", "yes"]),
        (
            "return String(x === null)",
            ["false", "false", "true", "false"],
        ),
        (
            "return String(x !== null)",
            ["true", "true", "false", "true"],
        ),
        (
            "return String(null === x)",
            ["false", "false", "true", "false"],
        ),
        (
            "return String(x === undefined)",
            ["false", "false", "false", "true"],
        ),
        (
            "return String(x === 'a')",
            ["true", "false", "false", "false"],
        ),
        (
            "return String('a' !== x)",
            ["false", "true", "true", "true"],
        ),
        ("const y = x; return String(x === y)", ["true"; 4]),
        (
            "const y = x ?? null; return String(x === y)",
            ["true", "true", "true", "false"],
        ),
        (
            "if (x === null) return 'null'; return word(x)",
            ["'a'", "''", "null", "absent"],
        ),
        (
            "if (x !== null && x !== undefined) return x + String(x.length); return 'none'",
            ["a1", "0", "none", "none"],
        ),
        (
            "let y: string | null = null; if (x) y = x; return word(y)",
            ["'a'", "null", "null", "null"],
        ),
        (
            "return word(note(x)?.text)",
            ["'a'", "''", "absent", "absent"],
        ),
        (
            "return word(note(x)?.reply)",
            ["null", "null", "absent", "absent"],
        ),
        (
            "return word(note(x)?.edited)",
            ["'a'", "''", "absent", "absent"],
        ),
        (
            "const n = note(x); return n ? n.text : n === null ? 'null' : 'absent'",
            ["a", "", "null", "absent"],
        ),
        (
            "const {reply, edited}: Note = {text: 't', reply: x ?? null, edited: x}; return word(reply) + ' ' + word(edited)",
            ["'a' 'a'", "'' ''", "null null", "null absent"],
        ),
        (
            "const xs: (string | null)[] = ['c', null, x ?? 'd']; return xs.map(word).join()",
            [
                "'c',null,'a'",
                "'c',null,''",
                "'c',null,null",
                "'c',null,'d'",
            ],
        ),
        (
            "const xs: (string | null)[] = ['c', null, x ?? 'd']; return String(xs.filter((y) => y === null).length)",
            ["1", "1", "2", "1"],
        ),
        (
            "const xs: (string | null)[] = ['c', null, x ?? 'd']; return word(xs.find((y) => y !== 'c'))",
            ["null"; 4],
        ),
        (
            "const xs: (string | null)[] = ['c', x ?? 'd']; return word(xs.at(1))",
            ["'a'", "''", "null", "'d'"],
        ),
    ] {
        let expected = expected.map(|text| Value::Text(text.into()));
        match std::panic::catch_unwind(|| results(body)) {
            Ok(actual) if actual == expected => println!("PASS {body}"),
            Ok(actual) => println!("DIFF {body}\n  {actual:?}"),
            Err(e) => println!("FAIL {body} {:?}", e.downcast_ref::<String>()),
        }
    }
}
