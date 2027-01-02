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
    let helper = "function f(n: number): number { return n;\nconst m = 1; }";
    let d = refused(&handler_with(helper, "s.visible = f(1);"), "PLAN-61");
    assert_eq!((d.line, d.column), (4, 1), "{d:?}");
    assert!(d.message.contains("unreachable statement"), "{d:?}");
}

#[test]
fn a_case_of_a_switch_ends_with_a_jump() {
    let switch = |case: &str| {
        let types = "type Step = { kind: 'a'; by: number } | { kind: 'b' };";
        let body = format!(
            "const steps: Step[] = [{{ kind: 'b' }}]; for (const step of steps) {{ switch (step.kind) {{\n{case}\ncase 'b': break; }} }}"
        );
        handler_with(types, &body)
    };
    for jump in ["break;", "continue;", "return;", "throw new Error('no');"] {
        accepted(&switch(&format!("case 'a': s.visible = step.by; {jump}")));
        let d = refused(
            &switch(&format!("case 'a': {jump}\ns.visible = 1;")),
            "PLAN-61",
        );
        assert_eq!(d.line, 7, "{jump} {d:?}");
        assert_eq!(
            d.message,
            "unreachable statement after `return`, `throw`, `break` or `continue`"
        );
    }
    let d = refused(&switch("case 'a': s.visible = step.by;"), "Type error");
    assert_eq!(d.line, 6, "{d:?}");
    assert_eq!(
        d.message,
        "end each case with `break`, `continue`, `return` or `throw`"
    );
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

/// The compiler recommends this loop in place of `for … in`.
#[test]
fn the_names_of_a_record_replace_a_loop_over_its_properties() {
    let types = "type Rec = { a: number; b?: number }; function list(record: Rec): string { let t = ''; for (const key of Object.keys(record)) t += key; return t; }";
    for record in ["constant", "event.record", "s.record"] {
        let source = format!(
            "import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
type State = {{ record: Rec; out: Default<string, ''> }}; {types}
const run = handler<{{ record: Rec }}, State>((event, s) => {{
const constant: Rec = {{ a: 1 }};
for (const key of Object.keys({record})) s.out += key;
s.out += list({record});
}});
export default pattern((s: PatternState<State>) => ({{ run: run(s), names: list(s.record) }}));"
        );
        accepted(&request(&source));
    }
    let d = refused(
        &request(
            "import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
interface Item { name: string }
type State = { items: Item[]; out: Default<string, ''> };
const run = handler<void, State>((_, s) => { for (const item of s.items) {
for (const key of Object.keys(item)) s.out += key; } });
export default pattern((s: PatternState<State>) => ({ run: run(s) }));",
        ),
        "PLAN-61",
    );
    assert_eq!(d.line, 5, "{d:?}");
    assert!(d.message.contains("Copy the fields of a row"), "{d:?}");
}

/// Whether an optional field has a value is part of the record.
#[test]
fn the_names_of_a_secret_record_are_secret() {
    let source = |to: &str, record: &str| {
        request(&format!(
            r#"import {{handler, pattern, type Confidential, type PatternState}} from '@commonfabric/pattern-language';
type Alice = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type Rec = {{ a: number; b?: number }}; type State = {{ secret: Confidential<Rec, Alice>; visible: Rec; open: number; hidden: Confidential<number, Alice> }};
const run = handler<void, State>((_, s) => {{
s.{to} = Object.keys(s.{record}).length; }});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"#
        ))
    };
    let d = refused(&source("open", "secret"), "D18");
    assert_eq!(d.line, 5, "{d:?}");
    assert!(d.message.contains("reads secret"), "{d:?}");
    accepted(&source("open", "visible"));
    accepted(&source("hidden", "secret"));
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
    }
    for body in [
        "while (s.secret > 0) {}\ns.visible = 1;",
        "do {} while (s.secret > 0);\ns.visible = 1;",
        "for (let i = 0; i < s.secret; i++) {}\ns.visible = 1;",
        "for (let i = 0; i < 2; i += s.secret) {}\ns.visible = 1;",
        "let i = 0; for (i = s.secret; i < 2; i++);\ns.visible = 1;",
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

/// Checks that `body` compiles with a notice, and that the record of its write
/// names the secret as an input of the `role`.
#[track_caller]
fn decided_at_run_time(body: &str, role: &str) {
    let (compiled, _) = accepted(&handler(body));
    let [notice] = compiled.diagnostics.as_slice() else {
        panic!("{body}: {:?}", compiled.diagnostics)
    };
    assert_eq!(notice.rule, "D18", "{body}");
    assert_eq!(notice.severity, Severity::Notice, "{body}");
    let [write] = compiled.flows.as_slice() else {
        panic!("{body}: {:?}", compiled.flows)
    };
    assert_eq!(write.decision, flow::Decision::DecidedAtRunTime, "{body}");
    let reads = if role == "value" {
        &write.value
    } else {
        &write.branch
    };
    let named = reads.iter().any(|read| read.read == "secret");
    assert!(named, "{body}: {reads:?}");
}

/// The first pass writes before it reads the secret, so only admission can
/// refuse the write.
#[test]
fn a_write_before_the_jump_depends_on_the_passes_before_it() {
    for jump in ["return", "break", "continue"] {
        let jump = format!("if (s.secret > 0) {jump};");
        for body in [
            format!("for (const x of [1, 2]) {{ s.visible = x; {jump} }}"),
            format!("for (let i = 0; i < 2; i++) {{ s.visible = 1; {jump} }}"),
            format!("let i = 0; while (i < 2) {{ i++; s.visible = 1; {jump} }}"),
            format!("let i = 0; do {{ i++; s.visible = 1; {jump} }} while (i < 2);"),
            format!("for (;;) {{ for (const x of [1]) {{ s.visible = x; }} {jump} }}"),
        ] {
            decided_at_run_time(&body, "branch");
        }
        // The value of a local also depends on the jump.
        for body in [
            format!("for (const x of [1, 2]) {{ s.visible = n; {jump} n = 1; }}"),
            format!("for (let i = 0; i < 2; i++) {{ s.visible = n; {jump} n = 1; }}"),
            format!("while (s.gate) {{ s.visible = n; {jump} n = 1; }}"),
        ] {
            decided_at_run_time(&format!("let n = 0; {body}"), "value");
        }
    }
    let put = "function put(s: PatternState<State>): void { s.visible = 1; }";
    let body = "for (;;) { put(s); if (s.secret > 0) break; }";
    let (compiled, _) = accepted(&handler_with(put, body));
    let mut reads = compiled.flows[0].branch.iter();
    assert!(reads.any(|read| read.read == "secret"));
}

/// Every form of a loop gives one answer: an error only where each pass reads
/// the secret before it writes.
#[test]
fn a_write_that_some_passes_make_without_the_secret_is_decided_at_run_time() {
    for body in [
        "s.visible = 1; if (s.gate) { n = s.secret; }",
        "const q = s.visible > 1 ? s.secret : 0; s.visible = 1;",
        "const q = s.gate ? s.secret : 0; s.visible = 1;",
        "if (s.gate) { if (s.secret > 0) continue; } s.visible = 1;",
    ] {
        for head in [
            "for (const x of [1])",
            "for (const x of [1, 2])",
            "for (let i = 0; i < 2; i++)",
            "for (let i = 0; i < s.visible; i++)",
            "while (s.visible < 3)",
        ] {
            decided_at_run_time(&format!("let n = 0; {head} {{ {body} }}"), "branch");
        }
    }
    // One pass stands for the later ones when there are too many to follow.
    let body = "let n = 0; for (let i = 0; i < 99; i++) { s.visible = n; if (s.visible > 1) n = s.secret; }";
    decided_at_run_time(body, "value");
    for body in [
        "for (const x of [1, 2]) { const q = s.secret; s.visible = 1; }",
        "for (let i = 0; i < 2; i++) { const q = s.secret; s.visible = 1; }",
        "while (s.gate) { const q = s.secret; s.visible = 1; }",
        "const q = s.secret; for (let i = 0; i < 2; i++) { s.visible = 1; }",
    ] {
        let d = refused(&handler(body), "D18");
        assert!(d.message.contains("every reaching path"), "{body} {d:?}");
    }
}

/// The first pass adds a row without the secret, and admission checks that row
/// against the reads of all passes.
#[test]
fn a_row_added_before_a_later_pass_reads_the_secret_is_decided_at_run_time() {
    let source = |body: &str| {
        request(&format!(
            r#"import {{handler, pattern, type Confidential, type PatternState}} from '@commonfabric/pattern-language';
type Team = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type State = {{ rows: {{ n: number }}[]; secret: Confidential<number, Team>; gate: boolean }};
const run = handler<void, State>((_, s) => {{ for (const n of [1, 2]) {{ s.rows.push({{ n }}); {body} }} }});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"#
        ))
    };
    for body in [
        "if (s.secret > n) break;",
        "if (s.secret > n) return;",
        "if (s.gate) { if (s.secret > n) continue; }",
        "for (;;) { if (s.secret > n) break; if (s.gate) return; }",
    ] {
        let (compiled, _) = accepted(&source(body));
        let [write] = compiled.flows.as_slice() else {
            panic!("{body}: {:?}", compiled.flows)
        };
        assert_eq!(write.decision, flow::Decision::DecidedAtRunTime, "{body}");
        let named = write.branch.iter().any(|read| read.read == "secret");
        assert!(named, "{body}: {:?}", write.branch);
    }
}

/// The record of a write in a child names what the parent bound to the input
/// that an earlier pass read.
#[test]
fn a_childs_write_has_the_reads_its_parent_bound_to_an_earlier_pass() {
    for jump in ["break", "return"] {
        let source = format!(
            r#"import {{UI, handler, pattern, type Confidential, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Alice = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type State = {{ secret: number; visible: Default<number, 0> }};
type Parent = {{ secret: Confidential<number, Alice>; visible: Default<number, 0> }};
const save = handler<void, State>((_, s) => {{ for (;;) {{ s.visible = 1; if (s.secret > 0) {jump}; }} }});
export const Button = pattern((s: PatternState<State>) => ({{ [UI]: <button onClick={{save(s)}}>Save</button> }}));
export default pattern((s: PatternState<Parent>) => ({{ [UI]: <Button visible={{s.visible}} secret={{s.secret}} /> }}));"#
        );
        let (compiled, _) = linked(&request(&source));
        let mut flows = compiled.links.iter().flat_map(|child| &child.flows);
        let write = flows.find(|f| f.sink == "write to visible").unwrap();
        let mut reads = write.branch.iter().filter(|read| read.read == "secret");
        let lines: Vec<_> = reads.by_ref().map(|read| read.location.as_str()).collect();
        assert_eq!(lines.len(), 2, "{jump} {lines:?}");
        assert!(lines[0].starts_with("main.tsx:5:"), "{lines:?}");
        assert!(lines[1].starts_with("main.tsx:7:"), "{lines:?}");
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
    // A read of `it` ends the run where the row is absent. The statements after
    // it still run in the same pass and in the later ones.
    let (_, plan) = accepted(&removal(
        "",
        &each("const old = it.name;\ns.items.remove(row);\ns.log.push({ text: old });"),
    ));
    assert!(format!("{:?}", plan.functions).contains("InvalidValue"));
    for (body, line, message) in [
        (
            "const old = it.name;\ns.items.remove(row);\ns.log.push({ text: row.name + old });",
            11,
            "before the removal",
        ),
        (
            "if (it.group === row.group) continue;\ns.items.remove(it);",
            9,
            "after the loop",
        ),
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

/// A pattern with the outputs `total` for alice and `open` for bob.
fn view(helpers: &str, total: &str, open: &str) -> CompileRequest {
    request(&format!(
        r#"import {{pattern, type Confidential, type PatternState}} from '@commonfabric/pattern-language';
type Alice = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type Bob = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "bob" }}];
type State = {{ secret: Confidential<number, Alice>; visible: Confidential<number, Bob> }};
type Out = {{ total: Confidential<number, Alice>; open: Confidential<number, Bob> }}; {helpers}
export default pattern<State, Out>((s: PatternState<State>) => {{
const total = {total};
return {{ total,
open: {open} }}; }});"#
    ))
}

/// The body of a function whose number `limit` decides how the function ends.
const LIMITED: [&str; 9] = [
    "let n = 0; while (true) { if (limit > n) break; n++; } return 0;",
    "let n = 0; do { if (limit > n) break; n++; } while (n < 3); return 0;",
    "let n = 0; do { n++; } while (n < limit); return 0;",
    "let n = 0; for (let i = 0; i < 3; i++) { if (i > limit) continue; n = 1; } return n;",
    "for (const x of [1, 2]) { if (x > limit) break; } return 0;",
    "for (const x of [1, 2]) { if (x > limit) return 1; } return 0;",
    "const a: number[] = []; do { a.push(1); } while (a.length < limit); return a.length;",
    // This call throws where the date is out of range.
    "const at = Temporal.Instant.fromEpochMilliseconds(limit); return 0;",
    "for (const x of [1, 2]) { const at = Temporal.Instant.fromEpochMilliseconds(limit); } return 0;",
];

fn open_reads(request: &CompileRequest) -> Vec<String> {
    let (compiled, _) = accepted(request);
    let open = compiled.flows.iter().find(|f| f.sink == "output open");
    let open = open.expect("the flow of the output");
    assert_eq!(open.decision, flow::Decision::Allowed);
    let reads = open.value.iter().chain(&open.branch);
    let mut reads: Vec<_> = reads.map(|read| read.read.clone()).collect();
    reads.dedup();
    reads
}

#[test]
fn a_loop_in_a_function_decides_only_the_outputs_that_use_its_result() {
    for body in LIMITED {
        let helpers = format!("function f(limit: number): number {{ {body} }}");
        assert_eq!(
            open_reads(&view(&helpers, "f(s.secret)", "s.visible")),
            ["visible"],
            "{body}"
        );
    }
    let sum = "function sum(limit: number): number { let t = 0; for (const x of [limit]) t += x; return t; }";
    for total in ["sum(s.secret)", "sum(s.secret) + sum(1)"] {
        let reads = open_reads(&view(sum, total, "s.visible"));
        assert_eq!(reads, ["visible"], "{total}");
    }
}

#[test]
fn an_output_depends_on_the_jumps_in_the_functions_it_calls() {
    let uses = [
        "f(ARG)",
        "s.visible > 1 ? f(ARG) : 0",
        "s.visible > 1 && f(ARG) > 0 ? 1 : 0",
        "[1, 2].reduce((a, b) => a + f(ARG), 0)",
        "[1, 2].find((x) => f(ARG) > x) ?? 0",
        "[1, 2].map((x) => x + f(ARG)).at(0) ?? 0",
        "[1, 2].some((x) => f(ARG) > x) ? 1 : 0",
        // The function that calls `f` uses its result, or runs on after it.
        "inArm(ARG, s.visible)",
        "inLoop(ARG, s.visible)",
        "inCallback(ARG, s.visible)",
        "unused(ARG, s.visible)",
    ];
    for body in LIMITED {
        let helpers = format!(
            "function f(limit: number): number {{ {body} }} \
             function inArm(limit: number, n: number): number {{ return n > 1 ? f(limit) : 0; }} \
             function inLoop(limit: number, n: number): number {{ for (const x of [1, 2]) {{ if (f(limit) > x) break; }} return n; }} \
             function inCallback(limit: number, n: number): number {{ return [n].map((x) => f(limit) + x).at(0) ?? 0; }} \
             function unused(limit: number, n: number): number {{ const m = f(limit); return n; }}"
        );
        for site in uses {
            let open = |argument: &str| view(&helpers, "0", &site.replace("ARG", argument));
            let d = refused(&open("s.secret"), "D18");
            assert_eq!(d.line, 9, "{body} {site} {d:?}");
            assert!(d.message.contains("value reads secret"), "{body} {d:?}");
            assert_eq!(open_reads(&open("s.visible")), ["visible"], "{body} {site}");
        }
    }
}

#[test]
fn an_output_depends_on_the_loops_in_its_callbacks() {
    for looped in [
        "let n = 0; while (true) { if (limit > n) break; n++; }",
        "let n = 0; do { n++; } while (n < limit);",
        "for (const y of [1, 2]) { if (y > limit) break; }",
    ] {
        for result in [
            format!("return [1, 2].map((x) => {{ {looped} return x; }}).length;"),
            format!("return [1, 2].flatMap((x) => {{ {looped} return [x]; }}).at(0) ?? 0;"),
            format!("return [1, 2].filter((x) => {{ {looped} return x > 1; }}).length;"),
            format!("return [1, 2].find((x) => {{ {looped} return x > 1; }}) ?? 0;"),
            format!("return [1, 2].reduce((a, x) => {{ {looped} return a + x; }}, 0);"),
            format!(
                "return [2, 1].toSorted((a, b) => {{ {looped_a} return a - b; }}).at(0) ?? 0;",
                looped_a = looped.replace("limit", "a")
            ),
            format!("let t = 0; [1, 2].forEach((x) => {{ t += x; {looped} }}); return t;"),
        ] {
            let captured = !result.contains("toSorted");
            let helpers = format!("function g(limit: number): number {{ {result} }}");
            if captured {
                let d = refused(&view(&helpers, "0", "g(s.secret)"), "D18");
                assert!(d.message.contains("value reads secret"), "{result} {d:?}");
            }
            let reads = open_reads(&view(&helpers, "g(s.secret)", "g(s.visible)"));
            assert_eq!(reads.is_empty(), !captured, "{result} {reads:?}");
        }
    }
    // The callback of a view can have a loop that changes no local variable.
    let open = |limit: &str| {
        let site = format!(
            "[1].map((x) => {{ for (const y of [1, 2]) {{ if (y > {limit}) break; }} return x; }}).at(0) ?? 0"
        );
        view("", "0", &site)
    };
    let d = refused(&open("s.secret"), "D18");
    assert!(d.message.contains("value reads secret"), "{d:?}");
    assert_eq!(open_reads(&open("s.visible")), ["visible"]);
}

#[test]
fn a_loop_over_a_live_instance_decides_only_the_outputs_that_use_it() {
    let source = |total: &str, open: &str| {
        request(&format!(
            r#"import {{pattern, type Confidential, type InstanceRef, type PatternState}} from '@commonfabric/pattern-language';
type Alice = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type Bob = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "bob" }}];
type Row = {{ n: number }};
type Board = InstanceRef<{{ hidden: Confidential<Row[], Alice>; items: Row[] }}>;
type State = {{ board: Board; visible: Confidential<number, Bob> }};
type Out = {{ total: Confidential<number, Alice>; open: Confidential<number, Bob> }};
function first(rows: readonly Row[]): number {{ for (const row of rows) {{ if (row.n > 1) return 1; }} return 0; }}
function count(rows: readonly Row[]): number {{ let n = 0; while (true) {{ if (n >= rows.length) break; n++; }} return 0; }}
export default pattern<State, Out>((s: PatternState<State>) => {{
const total = {total};
return {{ total,
open: {open} }}; }});"#
        ))
    };
    for call in [
        "first(ROWS)",
        "count(ROWS)",
        "ROWS.map((row) => { for (const n of [1, 2]) { if (n > row.n) break; } return 1; }).length",
    ] {
        for rows in ["s.board.hidden", "s.board.hidden.slice(0, 3)"] {
            let total = call.replace("ROWS", rows);
            assert_eq!(open_reads(&source(&total, "s.visible")), ["visible"]);
        }
        for open in [call.to_owned(), format!("s.visible > 1 ? {call} : 0")] {
            let hidden = open.replace("ROWS", "s.board.hidden");
            let d = refused(&source("0", &hidden), "D18");
            assert!(d.message.contains("value reads hidden"), "{hidden} {d:?}");
            // The label of these rows is known when the view runs.
            for rows in ["s.board.items", "s.board.items.slice(0, 3)"] {
                let (compiled, _) = accepted(&source("0", &open.replace("ROWS", rows)));
                let mut flows = compiled.flows.iter();
                let flow = flows.find(|f| f.sink == "output open").unwrap();
                assert_eq!(flow.decision, flow::Decision::DecidedAtRunTime, "{open}");
                assert!(flow.value.iter().any(|read| read.read == "items"));
            }
        }
    }
}

/// A test before a loop does not narrow a variable that the loop assigns.
#[test]
fn a_later_pass_does_not_keep_what_a_test_before_the_loop_showed() {
    let source = |body: &str| {
        let types =
            "function maybe(n: number): string | undefined { return n > 0 ? 'a' : undefined; }";
        let body = format!(
            "let v = maybe(s.visible); let n = 0; if (v !== undefined) {{ {body} }} s.visible = n;"
        );
        handler_with(types, &body)
    };
    for body in [
        "while (n < 3) { n += v.length; if (n === 2) v = undefined; }",
        "while (v.length < 3) { n++; if (n === 2) v = undefined; }",
        "do { n += v.length; if (n === 2) v = undefined; } while (n < 3);",
        "do { n++; if (n === 2) v = undefined; } while (v.length < n);",
        "for (;;) { n += v.length; if (n === 2) v = undefined; if (n > 2) break; }",
        "for (;;) { n += v.length; if (n === 2) { v = undefined; continue; } if (n > 2) break; }",
        "for (;; n += v.length) { if (n > 2) break; if (n === 2) v = undefined; }",
        "for (const x of [1, 2]) { n += v.length; if (n === 2) v = undefined; }",
    ] {
        let d = refused(&source(body), "Type error");
        assert!(d.message.contains("narrow the receiver"), "{body} {d:?}");
        accepted(&source(&body.replace("v = undefined", "v = 'bb'")));
        // A pass that assigns and leaves the loop has no later pass.
        if body.contains("if (n === 2) v = undefined;") {
            let last = "if (n === 2) { v = undefined; break; }";
            let body = body.replace("if (n === 2) v = undefined;", last);
            accepted(&source(&body));
        }
    }
}

/// A loop ends with a value that is `null` only if each way out shows it.
#[test]
fn a_value_that_can_be_null_is_narrowed_in_a_loop_and_after_it() {
    let source = |body: &str| {
        let types = "function next(n: number): string | null { return n > 0 ? 'a' : null; }";
        handler_with(
            types,
            &format!("let x = next(s.visible); let n = 0; {body} s.visible = n;"),
        )
    };
    for body in [
        "while (x !== null) { n += x.length; x = next(n - 3); }",
        "for (;;) { if (x === null) break; n += x.length; x = next(n - 3); }",
        "for (; x !== null; x = next(n - 3)) { n += x.length; }",
        "while (x === null) { x = next(1); } n = x.length;",
        "do { x = next(1); } while (x === null); n = x.length;",
        "for (;;) { if (x !== null) break; x = next(1); } n = x.length;",
        "for (;;) { if (x === null) { x = next(1); continue; } n = x.length; break; }",
    ] {
        accepted(&source(body));
    }
    for body in [
        "while (x === null) { n += x.length; x = next(n); }",
        "while (x !== null) { x = next(n); n += x.length; }",
        "while (x === null) { if (n > 2) break; n++; x = next(n); } n = x.length;",
        "for (;;) { if (n > 2) break; if (x !== null) break; n++; x = next(n); } n = x.length;",
        "for (const y of [1, 2]) { if (x === null) continue; n += y; } n = x.length;",
        "if (x !== null) { while (n < 3) { n += x.length; x = next(n); } }",
    ] {
        let CompileResponse::Rejected(errors) = parity(&source(body)) else {
            panic!("{body}");
        };
        let error = &errors[0];
        assert_eq!(error.line, 5, "{body} {error:?}");
        let messages = [
            "the value can be null here",
            "unsupported member length for Null",
        ];
        let known = messages.iter().any(|m| error.message.contains(m));
        assert!(known, "{body} {error:?}");
    }
}

/// The number of lookups that `block` makes in a loop.
fn lookups_in_loops(block: &commonfabric_core_ir::plan::Block, looped: bool) -> usize {
    let lookups = block.instructions.iter().map(|i| match &i.operation {
        Operation::RowSeek { .. } => usize::from(looped),
        Operation::Loop { body, .. } => lookups_in_loops(body, true),
        Operation::Block { arm } => lookups_in_loops(&arm.body, looped),
        Operation::If { yes, no, .. } => {
            lookups_in_loops(&yes.body, looped) + lookups_in_loops(&no.body, looped)
        }
        _ => 0,
    });
    lookups.sum()
}

#[test]
fn a_lookup_in_a_loop_uses_an_index() {
    let source = |body: &str| {
        request(&format!(
            "import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
interface Item {{ name: string; next: string }}
type State = {{ items: Default<Item[], []>; out: Default<string, ''> }};
const run = handler<{{ name: string; names: string[] }}, State>((e, s) => {{ let name = e.name; {body} }});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"
        ))
    };
    for (body, lookups) in [
        (
            "for (const n of e.names) { if (s.items.some((i) => i.name === n)) break; }",
            1,
        ),
        (
            "for (;;) { const found = s.items.find((i) => i.name === name); if (found === undefined) break; name = found.next; }",
            1,
        ),
        (
            "while (s.items.some((i) => i.name === name)) { name += '1'; }",
            1,
        ),
        (
            "do { for (const i of s.items.filter((i) => i.name === name)) s.out += i.next; name += '1'; } while (s.items.some((i) => i.name === name));",
            2,
        ),
        (
            "for (let n = 0; s.items.some((i) => i.name === name); n += s.items.filter((i) => i.name === name).length) { name += '1'; }",
            2,
        ),
    ] {
        let (compiled, plan) = accepted(&source(body));
        assert!(
            compiled.diagnostics.is_empty(),
            "{body}: {:?}",
            compiled.diagnostics
        );
        let handler = plan.handlers.values().next().unwrap().function;
        let body_of = &plan.functions[handler.0 as usize].body;
        assert_eq!(lookups_in_loops(body_of, false), lookups, "{body}");
        // The compiler visits a loop several times but reports a scan once.
        let (compiled, plan) = accepted(&source(
            &body.replace("=> i.name ===", "=> i.name.trim() ==="),
        ));
        let notices: Vec<_> = compiled.diagnostics.iter().map(|d| &*d.rule).collect();
        assert_eq!(notices, vec!["LANG-126"; lookups], "{body}");
        let body_of = &plan.functions[handler.0 as usize].body;
        assert_eq!(lookups_in_loops(body_of, false), 0, "{body}");
    }
}

/// A view skips the statements that no output needs.
#[test]
fn a_view_runs_an_endless_loop_of_a_function_whose_result_it_uses() {
    for (arguments, call) in [("s: State", "f(s)"), ("visible: number", "f(s.visible)")] {
        let helpers = format!(
            "function f({arguments}): number {{ while (true) {{}} return {}; }}",
            if call == "f(s)" {
                "s.visible"
            } else {
                "visible"
            }
        );
        for (open, loops) in [(call, 1), ("s.visible", 0)] {
            let (_, plan) = accepted(&view(&helpers, "0", open));
            let functions = plan.functions.iter();
            let instructions = functions.flat_map(|f| &f.body.instructions);
            let found = instructions.filter(|i| matches!(i.operation, Operation::Loop { .. }));
            assert_eq!(found.count(), loops, "{call} {open}");
        }
    }
}

#[test]
fn the_body_of_a_pattern_cannot_have_a_loop_with_a_test() {
    let source = |body: &str, find: &str| {
        request(&format!(
            "import {{pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Item = {{ name: string; n: number }};
type State = {{ count: number; items: Default<Item[], []> }};
export default pattern((s: PatternState<State>) => {{
const totals = new Map<string, number>();
{body}
return {{ total: totals.get('a') ?? 0,
find: (name: string) => {{ {find} return s.items.filter((i) => i.name === name); }} }};
}});"
        ))
    };
    for filled in [
        "if (i.n < 0) continue; totals.set(i.name, i.n);",
        "totals.set(i.name, i.n); if (i.n > 3) totals.delete(i.name);",
        "const seen = new Set<string>(); seen.add(i.name); seen.delete('b');",
    ] {
        accepted(&source(
            &format!("for (const i of s.items) {{ {filled} }}"),
            "",
        ));
    }
    for looped in [
        "while (true) {}",
        "while (s.count > 1) { break; }",
        "do {} while (s.count > 1);",
        "for (;;) {}",
        "for (const i of s.items) { while (i.n > 1) {} }",
    ] {
        for (request, line) in [(source(looped, ""), 6), (source("", looped), 8)] {
            let d = refused(&request, "LANG-116");
            assert_eq!(d.line, line, "{looped} {d:?}");
            assert!(d.message.contains("a function at module scope"), "{d:?}");
        }
    }
}

/// Every export depends on the list and the conditions of a loop in the body. A
/// function keeps them out of the exports that do not use its result.
#[test]
fn a_loop_in_the_body_of_a_pattern_is_read_by_every_export() {
    let count = "function count(items: Item[]): number { const seen = new Set<string>(); for (const i of items) { if (i.n > 0) seen.add(i.name); } return seen.has('a') ? 1 : 0; }";
    let source = |body: &str| {
        request(&format!(
            r#"import {{pattern, type Confidential, type PatternState}} from '@commonfabric/pattern-language';
type Team = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type Item = {{ name: string; n: Confidential<number, Team> }}; {count}
export default pattern((s: PatternState<{{ items: Item[]; open: number }}>) => {{
{body}
return {{ open: s.open }}; }});"#
        ))
    };
    let looped = |body: &str| {
        source(&format!(
            "const m = new Map<string, number>(); for (const i of s.items) {{ {body} }}"
        ))
    };
    let flow = private_output(&looped("if (i.n > 0) m.set(i.name, 1);"), "n");
    assert!(flow.location.starts_with("main.tsx:6:"), "{flow:?}");
    assert!(flow.branch.iter().any(|read| read.read == "n"), "{flow:?}");
    // Only an export that reads the `Map` depends on the values in it.
    accepted(&looped("m.set(i.name, i.n);"));
    accepted(&source("const m = count(s.items);"));
}

/// The record of a write in a loop names every read of the passes before it, so
/// the compiler charges those reads to its work budget.
#[test]
fn a_write_in_a_loop_charges_the_reads_of_the_passes_before_it() {
    let source = |first: &str, second: &str| {
        request(&format!(
            "import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
type State = {{ flag: boolean; rows: {{ n: number }}[] }};
const run = handler<void, State>((_, s) => {{
for (const row of s.rows) {{ {first} }}
for (const row of s.rows) {{ {second} }}
}});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"
        ))
    };
    let writes = "row.n = 1;\n".repeat(40);
    let reads = "if (s.flag) continue;\n".repeat(40);
    let apart = least_work(source(&writes, &reads));
    let together = least_work(source(&format!("{writes}{reads}"), ""));
    eprintln!("WORK OF PASSES {apart} {together}");
    // The report of each write copies the 40 reads, at 128 units and more.
    assert!(together > apart + 40 * 40 * 128, "{apart} {together}");
}

/// The least work budget that compiles `request`, up to 1,000 more.
fn least_work(mut request: CompileRequest) -> usize {
    let (mut refused, mut accepted) = (0, request.limits.work_budget);
    while accepted - refused > 1_000 {
        let budget = (refused + accepted) / 2;
        request.limits.work_budget = budget;
        match compile_in_process(&request) {
            CompileResponse::Rejected(_) => refused = budget,
            _ => accepted = budget,
        }
    }
    accepted
}

/// The work of a handler that has `statement` `times` times in the innermost of
/// `depth` loops.
fn work_of_nested_loops(statement: &str, times: usize, depth: usize) -> usize {
    let mut body = statement.repeat(times);
    for _ in 0..depth {
        body = format!("for (const row of s.rows) {{ {body} }}");
    }
    least_work(request(&format!(
        "import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
interface Row {{ n: number }}
interface Block {{ rows: Row[] }}
type State = {{ rows: Row[]; blocks: Block[] }};
const run = handler<void, State>((_, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ run: run(s) }}));"
    )))
}

/// A loop is lowered once if no pass leaves anything to the next, however many
/// loops it is in. What a pass makes for itself is no exception: a record, or
/// an array that holds rows from outside the pass.
#[test]
fn a_loop_in_a_loop_does_not_multiply_the_work() {
    let write = "row.n = 1;\n";
    let record = "{ const held = { n: row.n }; row.n = held.n; }\n";
    let array = "for (const block of s.blocks) block.rows = block.rows.filter((r) => r !== row);\n";
    // Four loops need less than `most` times the work of one.
    for (statement, times, most) in [(write, 40, 3), (record, 40, 3), (array, 4, 2)] {
        let [one, four] = [1, 4].map(|depth| work_of_nested_loops(statement, times, depth));
        eprintln!("WORK OF LOOPS {one} {four}");
        assert!(four < most * one, "{statement} {one} {four}");
    }
}

/// The compiler lowers a loop again until the facts about its variables settle.
/// Each time it needs the pattern that a creation in the loop names, and the
/// default of a column that a first row leaves out.
#[test]
fn an_instance_is_created_in_each_form_of_a_loop() {
    use commonfabric_core_ir::plan::Number;
    let create = "const shop: InstanceRef<Shown> = Shop({ name: 'Rye', reviews: [{ text }] }); s.shops.push({ shop });";
    let from_reference = "for (const kind of s.kinds) { const shop: InstanceRef<Shown> = kind.make({ name: 'Rye' }); s.shops.push({ shop }); }";
    let bind = "s.kinds.push({ make: Shop.bind({}) });";
    let send = "for (const { shop } of s.held) shop.add({ text });";
    for looped in [
        "CALL",
        "for (const word of ['a', 'b']) { CALL }",
        "for (const word of s.words) { CALL }",
        "for (const word of s.words) { if (word.text === text) { CALL break; } }",
        "for (const word of s.words) { if (word.text !== text) continue; CALL return; }",
        "let n = 0; for (const word of s.words) { n++; CALL } s.count = n;",
        "for (let i = 0; i < 2; i++) { CALL }",
        "let i = 0; while (i < 2) { i++; CALL }",
        "let i = 0; do { i++; CALL } while (i < 2);",
        "for (const word of s.words) { for (let i = 0; i < 2; i++) { if (i > 0) { CALL break; } } }",
    ] {
        for (call, targets) in [(create, 1), (from_reference, 1), (bind, 1), (send, 0)] {
            let body = looped.replace("CALL", call);
            let request = request(&format!(
                r#"import {{ type Default, handler, type InstanceRef, pattern, type PatternRef, type PatternState, UI, type Verb }} from "@commonfabric/pattern-language";
interface Shown {{ total: number }}
interface Review {{ text: string; stars: Default<number, 3> }}
type Inner = {{ name: string; reviews: Default<Review[], []> }};
export const Shop = pattern((s: PatternState<Inner>) => ({{ total: s.reviews.length, [UI]: <p>{{s.name}}</p> }}));
type State = {{
  shops: Default<{{ shop: InstanceRef<Shown> }}[], []>; words: Default<{{ text: string }}[], []>; count: Default<number, 0>;
  held: Default<{{ shop: InstanceRef<{{ add: Verb<{{ text: string }}> }}> }}[], []>;
  kinds: Default<{{ make: PatternRef<{{ name: string }}, Shown> }}[], []>;
}};
const run = handler<{{ text: string }}, State>(({{ text }}, s) => {{
{body}
}});
export default pattern((s: PatternState<State>) => ({{ run: run(s), totals: s.shops.map((row) => row.shop.total) }}));"#
            ));
            let (_, plan) = linked(&request);
            // The calls, and the places that give a review its default of 3.
            let (mut calls, mut defaults) = (0, 0);
            for function in &plan.functions {
                function.body.operations(&mut |op| match op {
                    Operation::InstanceCreate { .. }
                    | Operation::InstanceCreateRef { .. }
                    | Operation::PatternBind { .. }
                    | Operation::SendMember { .. } => calls += 1,
                    Operation::Constant { constant } => {
                        defaults += usize::from(matches!(
                            plan.constants[constant.0 as usize],
                            Constant::Value { value: Literal::Number { value }, .. }
                                if value == Number::new(3.)
                        ));
                    }
                    _ => {}
                });
            }
            let found = (calls, defaults, plan.sub_plans.len());
            assert_eq!(found, (1, usize::from(call == create), targets), "{body}");
        }
    }
}
