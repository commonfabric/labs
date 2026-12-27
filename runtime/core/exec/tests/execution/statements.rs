//! Runs `switch`, comma sequences and the ends of functions in a compiled
//! handler and in a pure function, and compares the engine with the reference interpreter.

use super::json::{App, text};
use super::*;
use commonfabric_core_exec::runtime::{Run, RunFault};

const HEADER: &str = r#"
    import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
    type Kind = "a" | "b" | "c";
    type Step = { kind: "add"; by: number } | { kind: "skip"; note: string; by: number } | { kind: "stop" };
    type State = { out: Default<string, ""> };
    function digit(n: number): string { return "0123456789".slice(n, n + 1); }
    function kindOf(text: string): Kind { return text === "a" ? "a" : text === "b" ? "b" : "c"; }
    function stepOf(text: string): Step {
        if (text === "a") return { kind: "add", by: 3 };
        if (text === "b") return { kind: "skip", note: "", by: 4 };
        return { kind: "stop" };
    }
"#;

/// A pattern with the handler `load`.
fn app(source: &str) -> App {
    App::new(&format!(
        "{HEADER}{source}
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
    ))
}

/// Runs `body` for the texts "a", "b" and "c", in a handler and in a pure
/// function, with `helpers` beside it. `body` adds to `log`.
#[track_caller]
fn check_with(helpers: &str, body: &str, expected: [&str; 3]) {
    let handler = format!(
        "const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            let log = ''; {body}
            s.out = log;
        }});"
    );
    let function = format!(
        "function trace(text: string): string {{
            let log = ''; {body}
            return log;
        }}
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{ s.out = trace(text); }});"
    );
    for source in [handler, function] {
        let mut app = app(&format!("{helpers}{source}"));
        for (input, expected) in ["a", "b", "c"].into_iter().zip(expected) {
            let run = app.load_as_reference(input, 1_000_000);
            assert!(run.result.is_ok(), "{body} {input}: {:?}", run.result);
            assert_eq!(app.written(&run, "out"), text(expected), "{body} {input}");
        }
    }
}

#[track_caller]
fn check(body: &str, expected: [&str; 3]) {
    check_with("", body, expected);
}

/// Checks what `function f(text: string)` with this result and body returns, and
/// a handler with the same result and body, and with the result left out.
#[track_caller]
fn returns(result: &str, body: &str, expected: [&str; 3]) {
    let helper = format!("function f(text: string): {result} {{ {body} }}");
    check_with(&helper, "log += f(text) ?? '-';", expected);
    for result in [format!(": {result}"), String::new()] {
        handler_returns(&result, body, expected.map(|value| ("", value)));
    }
}

/// Runs `body` as a handler for the texts "a", "b" and "c". Checks what each run
/// leaves in `out` and what it returns, where "-" stands for no value.
#[track_caller]
fn handler_returns(result: &str, body: &str, expected: [(&str, &str); 3]) {
    let mut app = app(&format!(
        "const load = handler<{{text: string}}, State>(({{text}}, s){result} => {{ s.out = ''; {body} }});"
    ));
    for (input, (out, value)) in ["a", "b", "c"].into_iter().zip(expected) {
        let run = app.load_as_reference(input, 1_000_000);
        assert_eq!(returned(&run), text(value), "{body} {input}");
        assert_eq!(app.written(&run, "out"), text(out), "{body} {input}");
    }
}

#[track_caller]
fn returned(run: &Run) -> Value {
    match &*run.result.as_ref().unwrap().value {
        Value::Undefined => text("-"),
        Value::Some(value) => (*value.value).clone(),
        value => value.clone(),
    }
}

#[test]
fn a_switch_runs_the_case_that_equals_its_value() {
    for (body, expected) in [
        (
            "switch (kindOf(text)) { case 'a': log += '1'; break; case 'b': log += '2'; break; case 'c': log += '3'; break; }",
            ["1", "2", "3"],
        ),
        (
            "switch (text) { case 'a': log += '1'; break; case 'b': log += '2'; }",
            ["1", "2", ""],
        ),
        (
            "const n = text === 'a' ? 1 : text === 'b' ? -1 : 0.5; switch (n) { case 1: log += '1'; break; case -1: log += '2'; break; case 0.5: log += '3'; break; }",
            ["1", "2", "3"],
        ),
        (
            "switch (text === 'a') { case true: log += 'y'; break; case false: log += 'n'; break; }",
            ["y", "n", "n"],
        ),
        (
            "const known = text === 'c' ? undefined : text; switch (known) { case 'a': log += '1'; break; case undefined: log += 'u'; break; default: log += 'd'; }",
            ["1", "d", "u"],
        ),
        // The value is read once, before the cases.
        (
            "let n = text; switch (n) { case 'a': n = 'b'; log += '1'; break; case 'b': log += '2'; break; } log += n;",
            ["1b", "2b", "c"],
        ),
        // A case can be any value of the same type.
        (
            "const first = 'a'; switch (text) { case first: log += '1'; break; case digit(1): log += '2'; break; default: log += '3'; }",
            ["1", "3", "3"],
        ),
        ("switch (text) {} log += '.';", [".", ".", "."]),
        (
            "const p = stepOf(text); if (p.kind !== 'stop') { switch (p.by) {} } log += '.';",
            [".", ".", "."],
        ),
        (
            "switch (true) { case text === 'a': log += '1'; break; case text !== 'c': log += '2'; break; default: log += '3'; }",
            ["1", "2", "3"],
        ),
        (
            "['a', text].forEach((t) => { switch (t) { case 'a': log += '1'; break; default: log += t; } });",
            ["11", "1b", "1c"],
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn default_runs_when_no_case_matches_wherever_it_is_written() {
    for (body, expected) in [
        (
            "switch (text) { case 'a': log += '1'; break; default: log += 'd'; }",
            ["1", "d", "d"],
        ),
        (
            "switch (text) { default: log += 'd'; break; case 'a': log += '1'; break; }",
            ["1", "d", "d"],
        ),
        ("switch (text) { default: log += 'd'; }", ["d", "d", "d"]),
        (
            "switch (kindOf(text)) { case 'a': log += '1'; break; case 'b': log += '2'; break; case 'c': log += '3'; break; default: throw new Error('no'); }",
            ["1", "2", "3"],
        ),
        (
            "const p = stepOf(text); switch (p.kind) { case 'add': log += digit(p.by); break; default: log += p.kind; }",
            ["3", "skip", "stop"],
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn cases_can_share_their_statements() {
    for (body, expected) in [
        (
            "switch (text) { case 'a': case 'b': log += '1'; break; default: log += 'd'; }",
            ["1", "1", "d"],
        ),
        (
            "switch (text) { case 'a': log += '1'; break; case 'b': default: log += 'd'; }",
            ["1", "d", "d"],
        ),
        (
            "switch (kindOf(text)) { case 'a': break; case 'b': case 'c': log += '1'; }",
            ["", "1", "1"],
        ),
        // The first case that matches decides, also where it is `default`.
        (
            "switch (true) { default: case text === 'a': log += 'd'; break; case text !== 'c': log += '2'; }",
            ["d", "2", "d"],
        ),
        (
            "for (const c of ['a', 'b']) { switch (c) { case 'b': default: if (text === 'c') continue; log += 'd'; break; case text: log += '1'; } log += '.'; }",
            ["1.d.", "d.d.", ""],
        ),
        // Both variants have `by`, in different places.
        (
            "const p = stepOf(text); switch (p.kind) { case 'add': case 'skip': log += digit(p.by); break; case 'stop': log += '.'; break; }",
            ["3", "4", "."],
        ),
        (
            "switch (text) { case 'a': case 'b': } log += '.';",
            [".", ".", "."],
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn a_jump_in_a_case_leaves_the_switch_or_the_loop_around_it() {
    for (body, expected) in [
        (
            "for (const c of ['a', 'b', 'c']) { switch (c) { case 'b': continue; case text: log += '!'; break; default: log += c; } log += '.'; }",
            ["!.c.", "a.c.", "a.!."],
        ),
        (
            "for (const c of ['a', 'b', 'c']) { switch (c) { case text: if (c === 'b') break; log += '!'; break; default: log += c; } log += '.'; }",
            ["!.b.c.", "a..c.", "a.b.!."],
        ),
        (
            "switch (text) { case 'a': for (let i = 0; ; i++) { if (i === 2) break; log += digit(i); } log += '.'; break; default: { log += 'd'; break; } }",
            ["01.", "d", "d"],
        ),
        (
            "switch (text) { case 'a': switch (kindOf(text)) { case 'a': log += '1'; break; default: log += '2'; } log += '.'; break; default: log += 'd'; }",
            ["1.", "d", "d"],
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn a_case_can_return_before_the_end_of_the_function() {
    for (result, body, expected) in [
        (
            "string",
            "const p = stepOf(text); switch (p.kind) { case 'add': return digit(p.by); case 'skip': break; case 'stop': return 's'; } return 'end';",
            ["3", "end", "s"],
        ),
        (
            "string",
            "switch (text) { case 'a': return '1'; case 'b': break; default: return 'd'; } return 'end';",
            ["1", "end", "d"],
        ),
        (
            "string",
            "for (const c of ['c', 'b']) { switch (c) { case text: return c; default: } } return 'end';",
            ["end", "b", "c"],
        ),
        (
            "string",
            "for (const c of ['a', 'b']) { for (const d of ['a', 'b', 'c']) { switch (d) { case text: if (c === 'b') return c + d; break; default: } } } return 'end';",
            ["ba", "bb", "bc"],
        ),
        (
            "number[]",
            "const all = [1]; switch (text) { case 'a': all.push(2); return all; case 'b': break; default: return [7]; } all.push(3); return all;",
            ["", "", ""],
        ),
    ] {
        if result == "number[]" {
            let helper = format!("function f(text: string): {result} {{ {body} }}");
            check_with(
                &helper,
                "for (const n of f(text)) log += digit(n);",
                ["12", "13", "7"],
            );
        } else {
            returns(result, body, expected);
        }
    }
}

#[test]
fn a_block_can_end_the_function() {
    for body in [
        "{ if (text === 'a') return '1'; return '2'; }",
        "{ { if (text === 'a') { return '1'; } } { return '2'; } }",
        "{ switch (text) { case 'a': return '1'; default: return '2'; } }",
        "let r = '2'; { if (text === 'a') r = '1'; } { return r; }",
    ] {
        returns("string", body, ["1", "2", "2"]);
        returns("string | undefined", body, ["1", "2", "2"]);
    }
    let error = "function f(text: string): string { { if (text === 'c') return '3'; } { throw new Error('no'); } }";
    check_with(
        error,
        "log += text === 'c' ? f(text) : text;",
        ["a", "b", "3"],
    );
}

#[test]
fn a_switch_can_follow_a_test_that_excludes_a_variant() {
    for body in [
        "const p = stepOf(text); if (p.kind === 'stop') return 's'; switch (p.kind) { case 'add': return digit(p.by); case 'skip': return digit(p.by); }",
        "const p = stepOf(text); switch (p.kind) { case 'stop': return 's'; case 'add': case 'skip': break; } switch (p.kind) { case 'add': return digit(p.by); case 'skip': return digit(p.by); }",
        "const p = stepOf(text); if (p.kind === 'stop') return 's'; let r = ''; switch (p.kind) { case 'add': r = digit(p.by); break; case 'skip': r = digit(p.by); break; } return r;",
    ] {
        returns("string", body, ["3", "4", "s"]);
    }
}

#[test]
fn a_function_needs_no_return_where_its_end_is_not_reached() {
    for body in [
        "if (text === 'a') { return '1'; } else if (text === 'b') { return '2'; } else { return '3'; }",
        "switch (text) { case 'a': return '1'; case 'b': return '2'; default: return '3'; }",
        "switch (kindOf(text)) { case 'a': return '1'; case 'b': return '2'; case 'c': return '3'; }",
        "const p = stepOf(text); switch (p.kind) { case 'add': if (p.by === 3) { return '1'; } else { return '0'; } case 'skip': return '2'; case 'stop': return '3'; }",
        "let i = 0; while (true) { i++; if ('abc'.slice(i - 1, i) === text) return digit(i); }",
        "for (let i = 1; ; i++) { if ('abc'.slice(i - 1, i) === text) return digit(i); }",
        "let i = 0; do { i++; if ('abc'.slice(i - 1, i) === text) return digit(i); } while (true);",
        "for (const c of [text]) { switch (c) { case 'a': return '1'; case 'b': return '2'; default: } } while (true) { switch (text) { case 'c': return '3'; default: } }",
        "if (text === 'a') return '1'; if (text === 'b') return '2'; if (text === 'c') return '3'; throw new Error('no');",
    ] {
        returns("string", body, ["1", "2", "3"]);
    }
}

#[test]
fn a_function_with_an_optional_result_returns_undefined_at_its_end() {
    for body in [
        "if (text === 'a') { return '1'; }",
        "switch (text) { case 'a': return '1'; }",
        "for (const c of ['a']) { if (c === text) return '1'; }",
        "while (true) { if (text === 'a') return '1'; break; }",
        "if (text !== 'a') return; return '1';",
        "switch (text) { case 'a': return '1'; default: return; }",
        "{ if (text === 'a') { return '1'; } return; }",
        "const p = stepOf(text); switch (p.kind) { case 'add': return '1'; case 'skip': if (p.by === 4) break; return '2'; case 'stop': { if (text === 'c') { break; } return '3'; } }",
    ] {
        returns("string | undefined", body, ["1", "-", "-"]);
    }
    // These jumps leave the loop and the inner `switch`.
    let body = "const p = stepOf(text); switch (p.kind) { case 'add': for (const c of ['x', 'y']) { if (c === 'x') break; } return '1'; case 'skip': switch (text) { case 'b': break; default: } return '2'; case 'stop': return '3'; }";
    returns("string", body, ["1", "2", "3"]);
}

#[test]
fn a_handler_keeps_what_it_wrote_before_a_return() {
    for body in [
        "if (text === 'a') return; if (text === 'b') return 'b'; s.out += '2'; return text;",
        "if (text === 'a') return undefined; if (text === 'b') return text; s.out += '2'; return 'c';",
        "if (text === 'a') { return; } else if (text === 'b') { return 'b'; } else { s.out += '2'; return text; }",
        "if (text !== 'a') { if (text === 'b') return text; s.out += '2'; return 'c'; }",
        "if (text === 'c') { s.out += '2'; return text; } if (text === 'b') return 'b'; return;",
        "switch (text) { case 'a': return; case 'b': return 'b'; } s.out += '2'; return text;",
        "switch (text) { case 'a': break; case 'b': return 'b'; default: s.out += '2'; return text; }",
        "for (const c of ['a', 'b']) { if (c !== text) continue; if (c === 'a') return; return c; } s.out += '2'; return text;",
        "for (let i = 0; i < 2; i++) { for (const c of ['a', 'b']) { if (c === text) { if (c === 'a') return; return c; } } } s.out += '2'; return text;",
        "let i = 0; while (i < 2) { i++; if (text === 'a') return; if (text === 'b' && i === 2) return text; } s.out += '2'; return text;",
        "do { if (text === 'a') return; if (text === 'b') return text; } while (false); s.out += '2'; return text;",
    ] {
        let body = format!("s.out = '1'; {body}");
        handler_returns("", &body, [("1", "-"), ("1", "b"), ("12", "c")]);
    }
    // A `return` can run a function that writes and returns nothing.
    let body = "const put = (value: string): void => { s.out += value; }; \
                if (text === 'a') return put('1'); put(text === 'b' ? '1' : '12'); return text;";
    handler_returns("", body, [("1", "-"), ("1", "b"), ("12", "c")]);
    // A pass of the loop that ended before the `return` keeps its writes too.
    let body =
        "for (const c of ['a', 'b', 'c']) { s.out += c; if (c === text) return c; s.out += '.'; }";
    handler_returns("", body, [("a", "a"), ("a.b", "b"), ("a.b.c", "c")]);
}

/// Which `return` ran tells something about the private value.
#[test]
fn a_result_has_the_label_of_what_chose_its_return() {
    for body in [
        "if (s.out === text) return '1'; return '2';",
        "if (s.out !== text) return; return '1';",
        "for (const c of ['a']) if (c === s.out) return '1';",
    ] {
        let mut app = app(&format!(
            "const load = handler<{{text: string}}, State>(({{text}}, s) => {{ {body} }});"
        ));
        let private = app
            .labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("alice".into())]],
                ..Default::default()
            })
            .unwrap();
        let out = app.field("out");
        let row = app.world.rows.get_mut(&app.row).unwrap();
        row.fields
            .insert(out, Datum::new(text("a"), private.clone()));
        for input in ["a", "b"] {
            let run = app.load_as_reference(input, 1_000_000);
            assert_eq!(run.branch_label, private, "{body}");
            assert_eq!(run.result.unwrap().label, private, "{body}");
        }
    }
}

/// A helper is compiled for the types of its arguments, which can have fewer
/// values than its parameters.
#[test]
fn a_case_can_name_a_value_that_the_argument_never_has() {
    let helpers = "
        function kind(k: Kind): string { switch (k) { case 'c': return '3'; case 'a': return '1'; case 'b': return '2'; } }
        function step(p: Step): string { switch (p.kind) { case 'stop': return '3'; case 'add': return '1'; case 'skip': return '2'; } }
        function named(p: Step): string { let r = ''; switch (p.kind) { case 'stop': r = '3'; break; case 'add': r = '1'; break; case 'skip': r = '2'; break; } return r; }
        function maybe(x: string | undefined): string { switch (x) { case undefined: return '3'; case 'a': return '1'; default: return '2'; } }
        function last(k: Kind): string { return k === 'c' ? '3' : k !== 'a' ? '2' : '1'; }";
    for call in [
        "kind(text === 'a' ? 'a' : 'b')",
        "last(text === 'a' ? 'a' : 'b')",
        "maybe(text)",
    ] {
        check_with(helpers, &format!("log += {call};"), ["1", "2", "2"]);
    }
    for call in [
        "kind(kindOf(text))",
        "last(kindOf(text))",
        "maybe(text === 'c' ? undefined : text)",
        "step(stepOf(text))",
        "named(stepOf(text))",
    ] {
        check_with(helpers, &format!("log += {call};"), ["1", "2", "3"]);
    }
    for name in ["step", "named"] {
        let body = format!(
            "const p = stepOf(text); if (p.kind === 'stop') {{ log += '-'; }} else {{ log += {name}(p); }}"
        );
        check_with(helpers, &body, ["1", "2", "-"]);
    }
}

#[test]
fn a_case_sees_what_the_tests_before_it_assigned() {
    for (body, expected) in [
        (
            "let n = 0; switch (true) { case ['a', 'b'].some((c) => { n += 1; return c === text; }): log += digit(n); break; default: log += digit(n) + 'd'; } log += digit(n);",
            ["11", "22", "2d2"],
        ),
        (
            "let n = 0; switch (text) { case 'a': n = 5; break; case ['b'].map((c) => { n += 1; return c; }).join(''): n += 6; break; default: n += 7; } log += digit(n);",
            ["5", "7", "8"],
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn a_comma_separates_steps_and_an_empty_statement_does_nothing() {
    for (body, expected) in [
        (
            "for (let i = 0, j = 3; i < j; i++, j--) { log += digit(i) + digit(j); }",
            "0312",
        ),
        (
            "let i = 0; let j = 0; for (i = 1, j = i + 2; i < j; i++, j = j - 1) { log += digit(i) + digit(j); } log += digit(j);",
            "132",
        ),
        (
            "let i = 0; let j = 5; i++, (j--, i += j); log += digit(i);",
            "5",
        ),
        (
            "let i = 1, j = i + 4; const k = j, l = k + 1; log += digit(j) + digit(l);",
            "56",
        ),
        ("let i = 0; for (; i < 3; i++); log += digit(i);", "3"),
        (";; log += '1';;", "1"),
        // `continue` runs both.
        (
            "for (let i = 0, j = 9; i < 3; i++, j--) { if (i === 1) continue; log += digit(j); }",
            "97",
        ),
    ] {
        check(body, [expected; 3]);
    }
}

#[test]
fn a_function_can_end_with_an_error() {
    let mut app = App::new(&format!(
        "{HEADER}
        function f(text: string): string {{ if (text === 'a') return '1'; throw new Error('unknown'); }}
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{ s.out = f(text); }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
    ));
    assert!(app.load_as_reference("a", 1_000_000).result.is_ok());
    let run = app.load_as_reference("b", 1_000_000);
    assert_eq!(
        run.result.unwrap_err().fault,
        RunFault::FailedAssertion("unknown".into())
    );
}

/// One `if` inside the other would pass the limit on nested blocks.
#[test]
fn a_switch_can_have_a_hundred_cases() {
    let cases: String = (0..100)
        .map(|n| format!("case {n}: log += '{n}'; break; "))
        .collect();
    let body = format!(
        "const n = text === 'a' ? 0 : text === 'b' ? 99 : 100; switch (n) {{ {cases} default: log += 'd'; }}"
    );
    check(&body, ["0", "99", "d"]);
}

#[test]
fn a_function_without_a_declared_result_can_end_with_a_switch() {
    for (body, expected) in [
        (
            "switch (text) { case 'a': return '1'; default: return '2'; }",
            ["1", "2", "2"],
        ),
        ("switch (text) { case 'a': return '1'; }", ["1", "-", "-"]),
    ] {
        let helper = format!("function f(text: string) {{ {body} }}");
        check_with(&helper, "log += f(text) ?? '-';", expected);
    }
}

/// The caller adds to an array that only an earlier `return` gave it.
#[test]
fn an_earlier_return_gives_away_its_array_before_a_final_error() {
    let helper = "function f(text: string): number[] { if (text !== 'z') { return [1]; } throw new Error('no'); }";
    let body = "const all = f(text); all.push(2); for (const n of all) log += digit(n);";
    check_with(helper, body, ["12"; 3]);
}

#[test]
fn a_matching_case_skips_the_tests_after_it() {
    let late = "function late(text: string, value: string): string {
        if (text === 'a') throw new Error('late');
        return value;
    }";
    for (body, expected) in [
        (
            "switch (text) { case 'a': case late(text, 'b'): log += '1'; break; default: log += 'd'; }",
            ["1", "1", "d"],
        ),
        (
            "switch (text) { case 'a': log += '1'; break; case late(text, 'b'): log += '2'; break; default: log += 'd'; }",
            ["1", "2", "d"],
        ),
        (
            "switch (text) { default: case 'a': case late(text, 'b'): log += '1'; break; case late(text, 'c'): log += '3'; }",
            ["1", "1", "3"],
        ),
    ] {
        check_with(late, body, expected);
    }
}
