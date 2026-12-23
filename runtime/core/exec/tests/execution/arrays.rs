//! Changes local arrays in a compiled handler and in a pure function, and
//! compares the engine with the reference interpreter.

use super::json::{App, text};
use commonfabric_core_exec::runtime::RunFault;

const HEADER: &str = r#"
    import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
    type State = { out: Default<string, ""> };
    type Item = { name: string; size: number };
    function digit(n: number): string { return "0123456789".slice(n, n + 1); }
    function show(items: readonly number[]): string { return items.map((n) => digit(n)).join(""); }
"#;

/// Runs `body`, which adds to `log`, in a handler and in a pure function.
#[track_caller]
fn check(body: &str, expected: &str) {
    let handler = format!(
        "const load = handler<{{text: string}}, State>(({{text}}, s) => {{ let log = ''; {body} s.out = log; }});"
    );
    let function = format!(
        "function run(text: string): string {{ let log = ''; {body} return log; }}
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{ s.out = run(text); }});"
    );
    for source in [handler, function] {
        let mut app = App::new(&format!(
            "{HEADER}{source}
            export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
        ));
        let run = app.load_as_reference("b", 1_000_000);
        assert!(run.result.is_ok(), "{body}: {:?}", run.result);
        assert_eq!(app.written(&run, "out"), text(expected), "{body}");
    }
}

#[test]
fn pop_and_shift_return_what_they_remove() {
    for (body, expected) in [
        (
            "const a = [1, 2, 3]; const x = a.pop(); log = show(a) + digit(x ?? 0);",
            "123",
        ),
        (
            "const a = [1, 2, 3]; const x = a.shift(); log = show(a) + digit(x ?? 0);",
            "231",
        ),
        (
            "const a: number[] = []; log = (a.pop() === undefined ? 'p' : '') + (a.shift() === undefined ? 's' : '') + show(a);",
            "ps",
        ),
        (
            "const a = [1, 2]; a.pop(); a.pop(); a.pop(); log = digit(a.length);",
            "0",
        ),
        // A work list.
        (
            "const todo = [3]; while (todo.length > 0) { const n = todo.pop(); if (n === undefined) break; log += digit(n); if (n > 0) { todo.push(n - 1); if (n > 2) todo.push(0); } }",
            "30210",
        ),
        (
            "const todo = [2]; for (let n = todo.shift(); n !== undefined; n = todo.shift()) { log += digit(n); if (n > 0) todo.push(n - 1, 0); }",
            "21000",
        ),
        (
            "const items: Item[] = [{ name: 'a', size: 1 }, { name: 'b', size: 2 }]; const last = items.pop(); if (last) log = last.name + digit(last.size) + digit(items.length);",
            "b21",
        ),
        (
            "const maybe: (number | undefined)[] = [1, undefined]; const x = maybe.pop(); log = (x === undefined ? 'u' : 'n') + digit(maybe.length);",
            "u1",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn unshift_and_splice_insert_in_order() {
    for (body, expected) in [
        (
            "const a = [3]; const n = a.unshift(1, 2); log = show(a) + digit(n);",
            "1233",
        ),
        (
            "const a = [3]; const n = a.unshift(); log = show(a) + digit(n);",
            "31",
        ),
        (
            "const a = [1, 2, 3, 4]; const b = a.splice(1, 2); log = show(a) + '-' + show(b);",
            "14-23",
        ),
        (
            "const a = [1, 2, 3, 4]; const b = a.splice(1, 1, 7, 8, 9); log = show(a) + '-' + show(b);",
            "178934-2",
        ),
        (
            "const a = [1, 2, 3, 4]; const b = a.splice(2); log = show(a) + '-' + show(b);",
            "12-34",
        ),
        (
            "const a = [1, 2, 3, 4]; const b = a.splice(-1, 9, 5); log = show(a) + '-' + show(b);",
            "1235-4",
        ),
        (
            "const a = [1, 2]; const b = a.splice(9, 1, 5); log = show(a) + '-' + show(b);",
            "125-",
        ),
        (
            "const a = [1, 2]; const b = a.splice(0, -3, 5); log = show(a) + '-' + show(b);",
            "512-",
        ),
        // The arguments run before the change.
        (
            "const a = [1, 2, 3]; a.splice(0, 1, a.pop() ?? 0, a.length); log = show(a);",
            "322",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn sort_reverse_and_fill_change_the_array_and_return_it() {
    for (body, expected) in [
        (
            "const a = [2, 3, 1]; const b = a.sort((x, y) => x - y); log = show(a); b.push(9); log += show(a);",
            "1231239",
        ),
        (
            "const a = ['b', 'c', 'a']; a.sort(); log = a.join('');",
            "abc",
        ),
        (
            "const a = [1, 2, 3]; const b = a.reverse(); b.pop(); log = show(a);",
            "32",
        ),
        (
            "const a = [1, 2, 3, 4]; const b = a.fill(7, 1, 3); b.pop(); log = show(a);",
            "177",
        ),
        ("const a = [1, 2]; a.fill(0); log = show(a);", "00"),
        ("const a = [1, 2, 3]; a.fill(0, -1); log = show(a);", "120"),
        (
            "const items: Item[] = [{ name: 'b', size: 2 }, { name: 'a', size: 1 }]; items.sort((x, y) => x.size - y.size); log = items.map((i) => i.name).join('');",
            "ab",
        ),
        (
            "const words: ('go' | 'back')[] = ['go', 'back']; words.sort(); log = words.join('');",
            "backgo",
        ),
        (
            "const a = [3, 1, 2]; log = show(a.toSorted((x, y) => x - y)) + show(a);",
            "123312",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn an_index_reads_an_element_or_undefined() {
    for (body, expected) in [
        (
            "const a = [1, 2, 3]; log = digit(a[0] ?? 9) + digit(a[2] ?? 9) + digit(a[3] ?? 9);",
            "139",
        ),
        // Unlike `at`, a negative index does not count from the end.
        (
            "const a = [1, 2, 3]; const i = 0 - 1; log = digit(a[i] ?? 9) + digit(a.at(i) ?? 9);",
            "93",
        ),
        (
            "const a = [1, 2, 3]; log = digit(a[0.5] ?? 9) + digit(a.at(0.5) ?? 9);",
            "91",
        ),
        (
            "const a = [1, 2]; const none = 0 / 0; log = digit(a[none] ?? 9);",
            "9",
        ),
        (
            "const a = [1, 2, 3]; for (let i = 0; i < a.length; i++) { const n = a[i]; if (n !== undefined) log += digit(n); }",
            "123",
        ),
        (
            "const a = [[1, 2], [3]]; log = show(a[0] ?? []) + digit(a[1]?.[0] ?? 9);",
            "123",
        ),
        (
            "log = (text[0] ?? '-') + (text[1] ?? '-') + ('xyz'[1] ?? '-');",
            "b-y",
        ),
        (
            "log = 'one two'.split(' ', 1)[0] + ('one two'.split(' ')[1] ?? '-');",
            "onetwo",
        ),
        (
            "const maybe: (number | undefined)[] = [undefined, 1]; log = digit(maybe[0] ?? 8) + digit(maybe[1] ?? 9);",
            "81",
        ),
    ] {
        check(body, expected);
    }
}

#[test]
fn an_assignment_by_index_replaces_or_appends() {
    for (body, expected) in [
        ("const a = [1, 2, 3]; a[1] = 7; log = show(a);", "173"),
        (
            "const a = [1, 2]; a[a.length] = 3; a[3] = 4; log = show(a);",
            "1234",
        ),
        (
            "const a: number[] = []; for (let i = 0; i < 4; i++) a[i] = i; log = show(a);",
            "0123",
        ),
        (
            "const a = [1, 2, 3]; const x = a[0] ?? 0; a[0] = a[2] ?? 0; a[2] = x; log = show(a);",
            "321",
        ),
        // The value runs before the change and can move the end.
        (
            "const a = [1]; a[a.length] = a.push(5); log = show(a);",
            "12",
        ),
        (
            "const a = [[1], [2]]; a[0] = [3, 4]; log = a.map((b) => show(b)).join('-');",
            "34-2",
        ),
        (
            "const items: Item[] = [{ name: 'a', size: 1 }]; items[0] = { name: 'z', size: 2 }; log = items.map((i) => i.name).join('');",
            "z",
        ),
    ] {
        check(body, expected);
    }
}

/// Runs a body that must refuse the event, and returns the cause.
#[track_caller]
fn refused(body: &str) -> RunFault {
    let mut app = App::new(&format!(
        "{HEADER}const load = handler<{{text: string}}, State>(({{text}}, s) => {{ let log = ''; {body} s.out = log + text; }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));"
    ));
    let run = app.load_as_reference("b", 1_000_000);
    run.result.unwrap_err().fault
}

#[test]
fn an_assignment_that_would_leave_a_hole_refuses_the_event() {
    for index in ["2", "-1", "0.5", "0 / 0", "1 / 0"] {
        assert_eq!(
            refused(&format!("const a = [1]; const i = {index}; a[i] = 5;")),
            RunFault::FailedAssertion(
                "Assign an index from 0 to the length of the array. An array has no holes".into()
            ),
            "{index}"
        );
    }
}
