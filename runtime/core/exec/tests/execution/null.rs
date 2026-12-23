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
        const bare = (x: string): Note => ({ text: x, reply: null });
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
        ("return word('c') + word(null)", ["'c'null"; 4]),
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
        ("return null || 'b'", ["b"; 4]),
        (
            "const y = null; return y || word(x)",
            ["'a'", "''", "null", "absent"],
        ),
        ("const y = x ? undefined : null; return y || 'b'", ["b"; 4]),
        (
            "return word((null || null) || x)",
            ["'a'", "''", "null", "absent"],
        ),
        ("return word(null && x)", ["null"; 4]),
        (
            "const y = null; if (y !== null) return 'other'; return word(y)",
            ["null"; 4],
        ),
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
        // A guard leaves `null` alone in one branch.
        (
            "const y = x === null ? x : null; return word(y)",
            ["null"; 4],
        ),
        (
            "const y = x === null ? x : 'b'; return word(y)",
            ["'b'", "'b'", "null", "'b'"],
        ),
        (
            "const y = x === 'a' ? undefined : null; return y === null ? 'null' : word(y)",
            ["absent", "null", "null", "null"],
        ),
        (
            "const y = x === 'a' ? undefined : null; return y !== null ? word(y) : word(y)",
            ["absent", "null", "null", "null"],
        ),
        (
            "const y: string | null = x === undefined ? 'c' : x; return word(y ?? undefined)",
            ["'a'", "''", "null", "'c'"],
        ),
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
            "const n = x === null ? undefined : x === undefined ? bare('b') : note(x); return word(n?.edited) + (n === undefined ? ' no row' : ' row')",
            ["'a' row", "'' row", "absent no row", "absent row"],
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
        (
            "let n = 0; for (const y of ['c', x ?? null]) if (y === null) n += 1; return String(n)",
            ["0", "0", "1", "1"],
        ),
        (
            "const xs: (string | null)[] = []; xs.push(null); xs.push(x ?? null); return xs.map(word).join()",
            ["null,'a'", "null,''", "null,null", "null,null"],
        ),
        (
            "const xs: (string | null)[] = [x ?? null]; return String(xs.includes(null))",
            ["false", "false", "true", "true"],
        ),
        (
            "const xs: (string | null)[] = [x ?? null]; return String(xs.indexOf(null))",
            ["-1", "-1", "0", "0"],
        ),
        (
            "const xs = ['c', x ?? null]; const n = xs.reduce((sum, y) => y === null ? sum : sum + y.length, 0); return String(n)",
            ["2", "1", "1", "1"],
        ),
        (
            "const n: number | null = x ? x.length : null; return n === null ? 'none' : String(n + 1)",
            ["2", "none", "none", "none"],
        ),
        (
            "const n: number | null = x ? x.length : null; return String((n ?? 5) === null)",
            ["false", "true", "true", "true"],
        ),
        (
            "const b: boolean | null = x === undefined ? null : x === 'a'; return b === false ? 'no' : b ? 'yes' : 'unknown'",
            ["yes", "no", "no", "unknown"],
        ),
        (
            "const k: 'open' | 'done' | null = x === 'a' ? 'open' : x === '' ? 'done' : null; return k === 'open' ? 'o' : k === null ? 'n' : k",
            ["o", "done", "n", "n"],
        ),
        (
            "const p: [string | null, number] = [x ?? null, 1]; const [q, r] = p; return word(q) + String(r)",
            ["'a'1", "''1", "null1", "null1"],
        ),
        (
            "return word(x === null || x === undefined ? null : x.trim())",
            ["'a'", "''", "null", "null"],
        ),
        (
            "const pick = (y: string | null): string | null => y === null ? null : y + '!'; return word(pick(x ?? null))",
            ["'a!'", "'!'", "null", "null"],
        ),
        (
            "const n = note(x); const m: Note | null = n === null || n === undefined ? null : n; return m === null ? 'null' : m.text",
            ["a", "", "null", "null"],
        ),
        (
            "const n: Note | null = x ? {text: x, reply: null} : null; const m = n === null ? {text: 'm', reply: null} : {text: n.text, reply: null}; return m.text",
            ["a", "m", "m", "m"],
        ),
        (
            "const y = x ?? null; if (y === null) return 'null'; const z: string = y; return z",
            ["a", "", "null", "null"],
        ),
        (
            "const y = x ?? null; const size = (z: string): number => z.length; return y === null ? 'null' : String(size(y))",
            ["1", "0", "null", "null"],
        ),
        (
            "if (x === undefined) return 'absent'; const y: string | null = x; return word(y)",
            ["'a'", "''", "null", "absent"],
        ),
        (
            "if (x === null) return 'null'; const y: string | undefined = x; return word(y)",
            ["'a'", "''", "null", "absent"],
        ),
        (
            "const y = x ?? null; const xs: string[] = y === null ? [] : [y]; return xs.join() + String(xs.length)",
            ["a1", "1", "0", "0"],
        ),
        (
            "return word(bare(x || '-').edited) + word(x === null ? 'n' : bare('b').reply)",
            ["absentnull", "absentnull", "absent'n'", "absentnull"],
        ),
        (
            "const ns: Note[] = [bare('b'), x ? {text: x, reply: x} : {text: 'e', reply: null}]; return ns.map((n) => word(n.reply)).join()",
            ["null,'a'", "null,null", "null,null", "null,null"],
        ),
        (
            "const xs: (string | null)[] | null = x ? ['c', x] : null; return xs === null ? 'null' : String(xs.length)",
            ["2", "null", "null", "null"],
        ),
    ] {
        let expected = expected.map(|text| Value::Text(text.into()));
        assert_eq!(results(body), expected, "{body}");
    }
}

#[test]
fn a_choice_between_null_and_a_value_carries_the_label_of_its_reason() {
    for body in [
        "s.out = known(RAW) === null ? 'none' : 'some'",
        "s.out = known(RAW) || 'none'",
        "s.out = early(RAW)",
        "s.out = JSON.stringify({ a: known(RAW) })",
        "const n: Note | null = RAW === '' ? null : { text: 'b' }; s.out = n?.text ?? 'none'",
        "let x: string | null = null; if (RAW !== '') x = 'a'; s.out = x === null ? 'none' : x",
        "const n: { a: string | null } = JSON.parse(RAW === '' ? '{\"a\":null}' : '{\"a\":\"b\"}'); s.out = n.a === null ? 'none' : n.a",
    ] {
        let source = r#"
            import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
            type State = { raw: Default<string, "">; out: Default<string, ""> };
            type Note = { text: string };
            const known = (raw: string): string | null => raw === "" ? null : raw;
            const early = (raw: string): string => {
                const x = known(raw);
                if (x === null) return "none";
                return "some";
            };
            const load = handler<void, State>((_, s) => { PRIVATE });
            const clear = handler<void, State>((_, s) => { PUBLIC });
            export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s), clear: clear(s)}));
        "#;
        let mut app = App::new(
            &source
                .replace("PRIVATE", &body.replace("RAW", "s.raw"))
                .replace("PUBLIC", &body.replace("RAW", "''")),
        );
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
    for body in [
        "return x === null ? 'null' : x === undefined ? 'absent' : x",
        "const y = x ?? 'b'; return y === null ? 'null' : y",
        "return x || 'b'",
        "const y = x === '' ? null : x; if (y === null) return 'null'; return y ?? 'absent'",
        "let y = x; for (const s of ['1', '2']) { y = y === null ? s : null; } return y === null ? 'null' : y ?? 'absent'",
        "const n: Note | null = x === null ? null : { a: x ?? null }; return n === null ? 'null' : n.a === null ? 'inner' : n.a",
        "return JSON.stringify({ a: x ?? null })",
        "const n: Note = JSON.parse(raw); return n.a === null ? 'null' : n.a",
        "const n: Note | null = JSON.parse(raw); return n === null ? 'null' : 'note'",
    ] {
        let source = r#"
            import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
            type State = { out: Default<string, ""> };
            type Note = { a: string | null };
            const run = (raw: string): string => {
                const x: string | null | undefined = raw === "null" ? null : raw === "absent" ? undefined : raw;
                BODY;
            };
            const load = handler<{text: string}, State>(({text}, s) => { s.out = run(text); });
            export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
        "#;
        let mut app = App::new(&source.replace("BODY", body));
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
