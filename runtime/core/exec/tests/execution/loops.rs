//! Runs every loop statement in a compiled handler and in a pure function, and
//! compares the engine with the reference interpreter.

use super::json::{App, text};
use commonfabric_core_exec::runtime::RunFault;

const HEADER: &str = r#"
    import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
    type Step = { kind: "add"; by: number } | { kind: "skip" } | { kind: "stop" };
    type State = { out: Default<string, ""> };
    function digit(n: number): string { return "0123456789".slice(n, n + 1); }
"#;

/// Two patterns whose handler `load` writes what `body` adds to `log`. The
/// first runs `body` in the handler, and the second in a pure function. Both
/// can call the functions that `helpers` declares.
fn apps(helpers: &str, body: &str) -> [App; 2] {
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
    [handler, function].map(|source| {
        App::new(&format!(
            "{HEADER}{helpers}{source}
            export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
        ))
    })
}

#[track_caller]
fn check(body: &str, expected: &str) {
    check_with("", body, expected);
}

#[track_caller]
pub(super) fn check_with(helpers: &str, body: &str, expected: &str) {
    for mut app in apps(helpers, body) {
        let run = app.load_as_reference("abc", 1_000_000);
        assert!(run.result.is_ok(), "{body}: {:?}", run.result);
        assert_eq!(app.written(&run, "out"), text(expected), "{body}");
    }
}

#[test]
fn each_loop_statement_repeats_its_body_while_its_test_holds() {
    for (body, expected) in [
        ("let i = 0; while (i < 3) { log += digit(i); i++; }", "012"),
        ("let i = 5; while (i < 3) { log += digit(i); i++; }", ""),
        (
            "let i = 5; do { log += digit(i); i++; } while (i < 3);",
            "5",
        ),
        (
            "let i = 0; do { log += digit(i); i++; } while (i < 3);",
            "012",
        ),
        ("for (let i = 0; i < 3; i++) log += digit(i);", "012"),
        ("for (let i = 3; i < 3; i++) log += digit(i);", ""),
        (
            "let i = 0; for (i = 1; i < 3; i += 1) { log += digit(i); } log += digit(i);",
            "123",
        ),
        ("let i = 0; for (; i < 3;) { log += digit(i); i++; }", "012"),
        ("let i = 1; for (; i * i < 9; i++); log += digit(i);", "3"),
        (
            "let i = 0; for (;;) { if (i > 2) break; log += digit(i); i++; }",
            "012",
        ),
        (
            "let left = text; while (left) { log = left.slice(0, 1) + log; left = left.slice(1); }",
            "cba",
        ),
        (
            "let n = 27; let steps = 0; while (n !== 1) { n = n % 2 === 0 ? n / 2 : 3 * n + 1; steps++; } log += digit(steps - 105);",
            "6",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn break_leaves_the_innermost_loop() {
    for (body, expected) in [
        (
            "for (const c of ['a', 'b', 'c']) { if (c === 'b') break; log += c; }",
            "a",
        ),
        (
            "let i = 0; while (true) { i++; if (i === 3) break; log += digit(i); } log += '.';",
            "12.",
        ),
        (
            "let i = 0; do { i++; if (i === 3) { log += '!'; break; } log += digit(i); } while (true);",
            "12!",
        ),
        (
            "let i = 0; for (; i < 9; i++) { if (i === 2) break; log += digit(i); } log += digit(i);",
            "012",
        ),
        (
            "for (const c of ['a', 'b']) { for (let i = 0; ; i++) { if (i === 2) break; log += c + digit(i); } log += '.'; }",
            "a0a1.b0b1.",
        ),
        (
            "for (const c of ['a', 'b']) { let i = 0; while (i < 5) { do { log += digit(i); if (i === 1) break; i++; } while (i < 9); log += c; break; } }",
            "01a01b",
        ),
        ("for (const c of ['a', 'b']) { log += c; break; }", "a"),
        ("while (true) break; log += 'x';", "x"),
    ] {
        check(body, expected);
    }
}

#[test]
fn continue_starts_the_next_pass_of_the_innermost_loop() {
    for (body, expected) in [
        (
            "for (const c of ['a', 'b', 'c']) { if (c === 'b') continue; log += c; }",
            "ac",
        ),
        // The update runs, and so does the test after the body.
        (
            "for (let i = 0; i < 4; i++) { if (i === 1) continue; log += digit(i); }",
            "023",
        ),
        (
            "let i = 0; do { i++; if (i === 2) continue; log += digit(i); } while (i < 4);",
            "134",
        ),
        (
            "let i = 0; do { i++; log += digit(i); if (i > 0) continue; } while (i < 1);",
            "1",
        ),
        (
            "let i = 0; while (i < 4) { i++; if (i === 2) { log += '-'; continue; } log += digit(i); }",
            "1-34",
        ),
        (
            "for (const c of ['a', 'b']) { for (let i = 0; i < 3; i++) { if (i === 1) continue; log += c + digit(i); } if (c === 'a') continue; log += '.'; }",
            "a0a2b0b2.",
        ),
        (
            "for (let i = 0; i < 6; i++) { if (i % 2 === 0) continue; if (i === 5) break; log += digit(i); }",
            "13",
        ),
        ("for (const c of ['a', 'b']) { log += c; continue; }", "ab"),
        // A variable that a skipped pass changed keeps its value.
        (
            "let n = 0; for (const c of ['a', 'b', 'c']) { n++; if (c !== 'c') continue; log += digit(n); }",
            "3",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn a_switch_takes_break_and_leaves_continue_to_the_loop() {
    let steps = "const steps: Step[] = [
        { kind: 'add', by: 1 }, { kind: 'skip' }, { kind: 'add', by: 2 }, { kind: 'stop' }, { kind: 'add', by: 3 },
    ];";
    for (body, expected) in [
        (
            "for (const step of steps) {
                switch (step.kind) {
                    case 'add': log += digit(step.by); break;
                    case 'skip': continue;
                    case 'stop': log += '|'; break;
                }
                log += ',';
            }",
            "1,2,|,3,",
        ),
        (
            "for (const step of steps) {
                switch (step.kind) {
                    case 'add': { if (step.by === 2) break; log += digit(step.by); break; }
                    case 'skip': { if (log === '1,') { log += '?'; continue; } break; }
                    case 'stop': { if (log.length > 0) { while (true) { log += '|'; break; } break; } break; }
                }
                log += ',';
            }",
            "1,?,|,3,",
        ),
        (
            "let done = false;
            let i = -1;
            for (const step of steps) {
                i++;
                switch (step.kind) {
                    case 'add': { for (let n = 0; ; n++) { if (n === step.by) break; log += digit(i); } break; }
                    case 'skip': continue;
                    case 'stop': done = true; break;
                }
                if (done) break;
                log += ',';
            }",
            "0,22,",
        ),
    ] {
        check(&format!("{steps}{body}"), expected);
    }
}

#[test]
fn a_return_in_a_loop_ends_the_function() {
    let source = format!(
        "{HEADER}
        function first(text: string): string {{
            let i = 0;
            while (i < 9) {{
                for (;;) {{
                    if (text.slice(i, i + 1) === 'b') return 'at ' + digit(i);
                    break;
                }}
                i++;
            }}
            return 'none';
        }}
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            s.out = 'start';
            do {{
                s.out = first(text);
                if (text === 'abc') return;
                s.out = 'other';
            }} while (false);
            s.out = 'end';
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
    );
    let mut app = App::new(&source);
    for (event, expected) in [("abc", "at 1"), ("xyz", "end")] {
        let run = app.load_as_reference(event, 1_000_000);
        assert!(run.result.is_ok(), "{:?}", run.result);
        assert_eq!(app.written(&run, "out"), text(expected));
    }
}

#[test]
fn a_loop_tests_a_value_that_can_be_null() {
    for (body, expected) in [
        (
            "let left: string | null = text; while (left !== null) { log += left.slice(0, 1); left = left.length > 1 ? left.slice(1) : null; } const end: null = left; log += end === null ? '.' : '!';",
            "abc.",
        ),
        (
            "let x: number | null = 3; for (;;) { if (x === null) break; log += digit(x); x = x > 1 ? x - 1 : null; } const end: null = x; log += end === null ? '.' : '!';",
            "321.",
        ),
        (
            "let x: string | null = null; while (x === null) { x = log.length > 1 ? 'done' : null; log += '-'; } log += x.slice(0, 1);",
            "---d",
        ),
        (
            "let x: string | null = text; do { if (x === null) continue; log += x.slice(0, 1); x = x.length > 1 ? x.slice(1) : null; } while (x !== null); log += x === null ? '.' : '!';",
            "abc.",
        ),
        (
            "for (let x: string | null = text; x !== null; x = x.length > 2 ? x.slice(1) : null) { log += x.slice(0, 1); }",
            "ab",
        ),
        (
            "let last: string | null = null; for (const c of ['a', 'b']) { if (last !== null) { log += last; break; } last = c; } if (last !== null) log += last;",
            "aa",
        ),
        (
            "const values: (string | null)[] = ['a', null, 'b']; for (const v of values) { if (v === null) continue; log += v.slice(0, 1); }",
            "ab",
        ),
        (
            "let x: string | null | undefined = null; let i = 0; while (x === null || x === undefined) { i++; x = i > 2 ? 'e' : i > 1 ? undefined : null; } log += x.slice(0, 1) + digit(i);",
            "e3",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn an_endless_loop_stops_when_the_fuel_is_used() {
    for body in [
        "while (true) {}",
        "for (;;) { log += 'x'; }",
        "do { continue; } while (true);",
        "let i = 0; while (i < 1) { if (text) continue; i++; }",
        "const xs = [1]; for (const x of xs) { xs.push(x); }",
    ] {
        for mut app in apps("", body) {
            let run = app.load_as_reference("abc", 10_000);
            assert_eq!(
                run.result.unwrap_err().fault,
                RunFault::FuelExhausted,
                "{body}"
            );
            assert!(run.changes.is_empty());
        }
    }
}

#[test]
fn a_loop_visits_the_names_of_a_record() {
    for (body, expected) in [
        (
            "for (const key of Object.keys({ b: 1, a: 2 })) log += key;",
            "ab",
        ),
        (
            "const record: { a: number; b: string } = { a: 1, b: text }; for (const key of Object.keys(record)) { if (key === 'b') continue; log += key; }",
            "a",
        ),
        // A field without a value contributes no name.
        (
            "const record: { a?: number; b?: number; c: number } = { b: 1, c: 2 }; for (const key of Object.keys(record)) log += key;",
            "bc",
        ),
        // Array indexes come first, in the order of the numbers.
        (
            "const record = { b: 1, '10': 1, '9': 1, '09': 1 }; for (const key of Object.keys(record)) log += key + ' ';",
            "9 10 09 b ",
        ),
        (
            "const keys = Object.keys({ a: 1, b: 2 }); keys.push('c'); for (const key of keys) log += key; log += digit(Object.keys({ a: 1 }).length);",
            "abc1",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn a_function_starts_with_no_values_of_the_blocks_and_calls_before_it() {
    let helpers = r#"
        function sign(n: number): number { return n < 0 ? -1 : 1; }
        function order(list: number[], up: boolean): number[] {
            const own = [...list];
            if (up) own.sort((a, b) => sign(a - b)); else own.sort((a, b) => sign(b - a));
            return own;
        }"#;
    check_with(
        helpers,
        "for (const by of [1, -1]) {
            const own = order([2, 0, 1], by > 0); own.push(3); const kept = own;
            for (const n of own) { if (n === 1) continue; log += digit(n); }
            kept.push(by); log += digit(own.length);
        }",
        "02352035",
    );
}
