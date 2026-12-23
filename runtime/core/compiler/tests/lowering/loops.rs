//! Checks what the compiler refuses in a loop, and which reads it attributes to
//! a write around one.

use super::*;

/// A pattern whose handler has the statements `body`.
pub(super) fn handler(body: &str) -> CompileRequest {
    handler_with("", body)
}

/// Like [`handler`], with the functions `helpers` on the line before it.
pub(super) fn handler_with(helpers: &str, body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{handler, pattern, type Confidential, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Team = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type State = {{ secret: Confidential<number, Team>; visible: Default<number, 0>; gate: boolean; out: Default<string, ""> }}; {helpers}
const run = handler<void, State>((_, s) => {{
{body}
}});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"#
    ))
}

#[test]
fn code_that_a_jump_skips_is_refused() {
    for body in [
        "for (const x of [1]) {\nbreak;\ns.visible = x;\n}",
        "while (s.gate) {\ncontinue;\ns.visible = 1;\n}",
        "for (;;) { if (s.gate) {\nbreak;\ns.visible = 1;\n} }",
        "do {\nreturn;\ns.visible = 1;\n} while (s.gate);",
        "do {\nthrow new Error('no');\ns.visible = 1;\n} while (s.gate);",
    ] {
        let d = refused(&handler(body), "PLAN-61");
        assert_eq!(d.line, 7, "{body} {d:?}");
        assert!(d.message.contains("unreachable statement"), "{d:?}");
    }
}

#[test]
fn an_unsupported_loop_form_names_its_line_and_a_replacement() {
    for (body, message) in [
        (
            "\nouter: for (const x of [1]) { for (const y of [1]) { break outer; } }",
            "move the inner loop to a function",
        ),
        (
            "\nouter: while (s.gate) { while (s.gate) { continue outer; } }",
            "move the inner loop to a function",
        ),
        ("\nblock: { s.visible = 1; }", "move the inner loop"),
        (
            "\nfor (const key in { a: 1 }) { s.out = key; }",
            "Object.keys(record)",
        ),
    ] {
        let d = refused(&handler(body), "LANG-35");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains(message), "{d:?}");
    }
    let d = refused(
        &handler("\nfor (var i = 0; i < 2; i++) s.visible = i;"),
        "Unresolved type",
    );
    assert_eq!(d.line, 6);
    assert_eq!(d.message, "use const or let instead of var");
}

#[test]
fn a_callback_cannot_leave_the_loop_around_it() {
    for (jump, message) in [
        (
            "break",
            "`break` leaves a loop or a `switch` of the same function",
        ),
        (
            "continue",
            "`continue` belongs to a loop of the same function",
        ),
    ] {
        let d = refused(
            &handler(&format!(
                "let n = 0; for (const x of [1]) {{ [1].forEach((y) => {{ {jump}; }}); n = x; }}"
            )),
            "PLAN-61",
        );
        assert!(d.message.contains(message), "{d:?}");
    }
}

#[test]
fn a_public_write_after_a_jump_on_a_secret_is_refused() {
    let loops = |guard: &str, rest: &str| {
        [
            format!("for (const x of [1, 2]) {{ {guard} {rest} }}"),
            format!("for (let i = 0; i < 2; i++) {{ {guard} {rest} }}"),
            format!("let i = 0; while (i < 2) {{ i++; {guard} {rest} }}"),
            format!("let i = 0; do {{ i++; {guard} {rest} }} while (i < 2);"),
        ]
    };
    for jump in ["return", "break", "continue"] {
        let guard = format!("if (s.secret > 0) {jump};");
        for body in loops(&guard, "s.visible = 1;") {
            let d = refused(&handler(&body), "D18");
            assert!(d.message.contains("reads secret"), "{body} {d:?}");
        }
        for body in loops(&guard, "") {
            let d = refused(&handler(&format!("{body}\ns.visible = 1;")), "D18");
            assert_eq!(d.line, 6, "{body} {d:?}");
            assert!(d.message.contains("reads secret"), "{body} {d:?}");
        }
        // The value of a local also depends on the jump.
        for body in loops(&format!("s.visible = n; {guard}"), "n = 1;") {
            let d = refused(&handler(&format!("let n = 0; {body}")), "D18");
            assert!(d.message.contains("value reads secret"), "{body} {d:?}");
        }
    }
    for body in [
        "while (s.secret > 0) {}\ns.visible = 1;",
        "do {} while (s.secret > 0);\ns.visible = 1;",
        "for (let i = 0; i < s.secret; i++) {}\ns.visible = 1;",
        "for (let i = 0; i < 2; i += s.secret) {}\ns.visible = 1;",
        "while (s.secret > 0) {\ns.visible = 1; }",
        "for (let i = 0; i < s.secret; i++) {\ns.visible = 1; }",
    ] {
        let d = refused(&handler(body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("reads secret"), "{body} {d:?}");
    }
}

#[test]
fn a_read_in_a_helper_reaches_the_write_after_the_jump() {
    let helpers = "function inner(s: PatternState<Pick<State, 'secret'>>): boolean { return s.secret > 0; } function outer(s: PatternState<Pick<State, 'secret'>>): boolean { return inner(s); }";
    for body in [
        "for (const x of [1, 2]) { if (outer(s)) break;\ns.visible = x; }",
        "for (const x of [1, 2]) { if (outer(s)) continue;\ns.visible = x; }",
        "while (outer(s)) { break; }\ns.visible = 1;",
        "do { if (outer(s)) continue; } while (s.gate);\ns.visible = 1;",
    ] {
        let d = refused(&handler_with(helpers, body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("reads secret at main.tsx:3:"), "{d:?}");
    }
}

/// The first pass writes before it reads the secret, so only admission can
/// refuse the write.
#[test]
fn a_write_before_the_jump_depends_on_the_passes_before_it() {
    for jump in ["return", "break", "continue"] {
        for body in [
            format!("for (const x of [1, 2]) {{ s.visible = x; if (s.secret > 0) {jump}; }}"),
            format!(
                "let i = 0; do {{ i++; s.visible = 1; if (s.secret > 0) {jump}; }} while (i < 2);"
            ),
            format!(
                "for (;;) {{ for (const x of [1]) {{ s.visible = x; }} if (s.secret > 0) {jump}; }}"
            ),
        ] {
            let (compiled, _) = accepted(&handler(&body));
            let [write] = compiled.flows.as_slice() else {
                panic!("{body}: {:?}", compiled.flows)
            };
            assert_eq!(write.decision, flow::Decision::DecidedAtRunTime, "{body}");
            assert!(
                write.branch.iter().any(|read| read.read == "secret"),
                "{body}: {:?}",
                write.branch
            );
        }
    }
}

/// Each body runs for a row of the collection that it can remove.
#[test]
fn a_jump_carries_a_removal_only_to_the_code_that_follows_it() {
    let each = |body: &str| format!("for (const row of s.items) {{\n{body}\n}}");
    for body in [
        "if (row.group === name) {\ns.items.remove(row);\ncontinue;\n}\ns.log.push({ text: row.name });",
        "for (const n of ['a', 'b']) {\nif (row.name === n) {\ns.items.remove(row);\nbreak;\n}\ns.log.push({ text: row.name });\n}",
        "while (row.name === name) {\ns.items.remove(row);\nbreak;\n}",
    ] {
        accepted(&removal("", &each(body)));
    }
    for (body, line, message) in [
        (
            "for (const n of ['a', 'b']) {\nif (row.name === n) {\ns.items.remove(row);\nbreak;\n}\n}\ns.log.push({ text: row.name });",
            15,
            "before the removal",
        ),
        (
            "for (const n of ['a', 'b']) {\nif (row.name === n) {\ns.items.remove(row);\ncontinue;\n}\n}",
            10,
            "after the loop",
        ),
        (
            "while (row.name === name) {\ns.items.remove(row);\n}",
            9,
            "after the loop",
        ),
        (
            "do {\ns.items.remove(row);\n} while (row.name === name);",
            11,
            "before the removal",
        ),
        (
            "for (;;) {\nif (row.name === name) {\ns.items.remove(row);\nbreak;\n}\n}\ns.log.push({ text: row.name });",
            15,
            "before the removal",
        ),
    ] {
        let d = refused(&removal("", &each(body)), "LANG-44");
        assert_eq!(d.line, line, "{body} {d:?}");
        assert!(d.message.contains(message), "{body} {d:?}");
    }
}
