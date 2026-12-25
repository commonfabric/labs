//! Checks which reads the compiler attributes to a write in and after a
//! `switch`, and which statements it refuses.

use super::loops::{handler, handler_with};
use super::*;

/// The statement `switch` on a value that does not depend on the secret, once
/// for each of its two forms in a plan. `one` is a case and `rest` the others.
fn switches(one: &str, rest: &str) -> [String; 2] {
    [
        format!("switch (s.out) {{ case 'a': {one} default: {rest} }}"),
        format!(
            "const step = stepOf(s.gate); switch (step.kind) {{ case 'go': {one} case 'stop': {rest} }}"
        ),
    ]
}

const STEP: &str = "type Step = { kind: 'go' } | { kind: 'stop' }; function stepOf(gate: boolean): Step { if (gate) return { kind: 'go' }; return { kind: 'stop' }; }";

/// Checks that a write depends on the secret on some of its paths only. Then
/// the author gets a notice, and the run decides.
#[track_caller]
fn undecided(request: &CompileRequest) {
    let (compiled, _) = accepted(request);
    let [write] = compiled.flows.as_slice() else {
        panic!("{:?}", compiled.flows)
    };
    assert_eq!(
        write.decision,
        flow::Decision::DecidedAtRunTime,
        "{write:?}"
    );
    let mut reads = write.value.iter().chain(&write.branch);
    assert!(reads.any(|read| read.read == "secret"), "{write:?}");
    let [notice] = compiled.diagnostics.as_slice() else {
        panic!("{:?}", compiled.diagnostics)
    };
    assert_eq!(notice.severity, Severity::Notice);
    assert!(notice.message.contains("reads secret"), "{notice:?}");
}

#[test]
fn a_public_write_in_a_case_depends_on_the_value_of_the_switch() {
    for body in [
        "switch (s.secret) { case 1:\ns.visible = 1; }",
        "switch (s.secret) { case 1: break; default:\ns.visible = 1; }",
        "switch (s.secret) { case 1: case 2: break; case 3:\ns.visible = 1; }",
        // A case is reached only where the tests before it failed.
        "switch (s.visible) { case s.secret: break; case 3:\ns.visible = 1; }",
        "switch (s.visible) { case s.secret: break; default:\ns.visible = 1; }",
        "switch (s.visible) { default:\ns.visible = 1; break; case s.secret: break; }",
    ] {
        let d = refused(&handler(body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("reads secret"), "{body} {d:?}");
    }
    // The first test can match, and then the second one does not run.
    for body in [
        "switch (s.visible) { default: case 2: s.visible = 1; break; case s.secret: break; }",
        "switch (s.visible) { case 2: case s.secret: s.visible = 1; }",
    ] {
        undecided(&handler(body));
    }
}

#[test]
fn a_public_write_after_a_switch_depends_on_what_its_cases_read() {
    for one in [
        "if (s.secret > 0) return; break;",
        "if (s.secret > 0) throw new Error('no'); break;",
        "if (s.secret > 0) { return; } else { break; }",
    ] {
        for (one, rest) in [(one, "break;"), ("break;", one)] {
            for body in switches(one, rest) {
                undecided(&handler_with(STEP, &format!("{body} s.visible = 1;")));
            }
        }
        for body in switches(one, one) {
            let d = refused(
                &handler_with(STEP, &format!("{body}\ns.visible = 1;")),
                "D18",
            );
            assert_eq!(d.line, 6, "{body} {d:?}");
            assert!(d.message.contains("reads secret"), "{body} {d:?}");
        }
    }
    // The jump leaves the loop around the `switch`.
    let skip = "if (s.secret > 0) continue; break;";
    for body in switches(skip, "break;") {
        undecided(&handler_with(
            STEP,
            &format!("for (const x of [1]) {{ {body} s.visible = x; }}"),
        ));
    }
    for body in switches(skip, skip) {
        let body = format!("for (const x of [1, 2]) {{ {body}\ns.visible = x; }}");
        let d = refused(&handler_with(STEP, &body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
    }
    let d = refused(
        &handler("switch (s.secret) { case 1: return; }\ns.visible = 1;"),
        "D18",
    );
    assert_eq!(d.line, 6, "{d:?}");
}

#[test]
fn a_switch_does_not_change_what_is_known_about_another_write() {
    // Only one of the two paths reads the secret.
    let early = "if (s.gate) { if (s.secret > 0) return; } s.visible = 1;";
    for body in switches("break;", "break;") {
        undecided(&handler_with(STEP, &format!("{early} {body}")));
        undecided(&handler_with(STEP, &format!("{body} {early}")));
    }
}

#[test]
fn a_value_that_a_case_returns_carries_what_decided_it() {
    let helpers = |cases: &str| {
        format!(
            "{STEP} function pick(s: PatternState<Pick<State, 'secret' | 'out' | 'gate'>>): number {{ {cases} return 1; }}"
        )
    };
    let read = "if (s.secret > 0) return 1; break;";
    for cases in switches(read, "break;") {
        undecided(&handler_with(&helpers(&cases), "s.visible = pick(s);"));
    }
    for cases in switches(read, read) {
        let d = refused(
            &handler_with(&helpers(&cases), "s.visible = pick(s);"),
            "D18",
        );
        assert!(d.message.contains("reads secret"), "{cases} {d:?}");
    }
    // The end that `undefined` stands for depends on the earlier `return` too.
    let helpers = "function pick(s: PatternState<Pick<State, 'secret'>>): number | undefined { switch (s.secret) { case 1: return 1; } }";
    let d = refused(&handler_with(helpers, "s.visible = pick(s) ?? 1;"), "D18");
    assert!(d.message.contains("reads secret"), "{d:?}");
}

/// The write after the call runs only where no case refused the event.
#[test]
fn a_write_after_a_call_depends_on_what_a_case_throws_for() {
    let throws = "if (s.secret > 0) throw new Error('no'); return 1;";
    let helpers = |cases: &str| {
        format!(
            "{STEP} function pick(s: PatternState<Pick<State, 'secret' | 'out' | 'gate'>>): number {{ {cases} }}"
        )
    };
    let body = "const n = pick(s);\ns.visible = 1;";
    for (one, rest) in [(throws, "return 2;"), ("return 2;", throws)] {
        for cases in switches(one, rest) {
            undecided(&handler_with(&helpers(&cases), body));
        }
    }
    for cases in switches(throws, throws) {
        let d = refused(&handler_with(&helpers(&cases), body), "D18");
        assert_eq!(d.line, 6, "{cases} {d:?}");
        assert!(d.message.contains("reads secret"), "{cases} {d:?}");
    }
}

#[test]
fn a_case_can_depend_on_what_a_test_before_it_assigned() {
    let test = "[true].some((x) => { n = s.secret; return x; })";
    for cases in [
        format!("case {test}: s.visible = n; break; default:"),
        format!("case false: case {test}: s.visible = n; break; default:"),
        format!("case {test}: break; default: s.visible = n;"),
        format!("case {test}: break; case false: s.visible = n; break; default:"),
        format!("default: s.visible = n; break; case {test}: break;"),
    ] {
        let body = format!("let n = 0; switch (s.gate) {{ {cases} }}");
        let request = handler_with("", &body);
        let decision = match compile_in_process(&request) {
            CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } => compiled.flows[0].decision.clone(),
            CompileResponse::Rejected(errors) => {
                assert_eq!(errors[0].rule, "D18", "{body}: {errors:?}");
                continue;
            }
            response => panic!("{body}: {response:?}"),
        };
        assert_eq!(decision, flow::Decision::DecidedAtRunTime, "{body}");
    }
}

/// The caller changes the array that the function returned, and reads it by
/// its other name.
#[test]
fn a_function_that_returns_an_argument_shares_it_whatever_its_last_statement_is() {
    for body in [
        "if (n !== 1) return a; throw new Error('no');",
        "if (n !== 1) { return a; } else { throw new Error('no'); }",
        "switch (n) { case 1: return [3]; default: return a; }",
        "switch (n) { case 1: return a; default: throw new Error('no'); }",
        "if (n !== 1) { return a; } else { return [3]; }",
        "{ if (n !== 1) return a; return [3]; }",
        "while (true) { if (n !== 1) return a; }",
    ] {
        let helpers = format!(
            "function f(a: number[], n: number): number[] {{ {body} }}
function pick(n: number): number {{ const a = [1]; const b = f(a, 2); b.push(n); return a.length === 1 ? 1 : a.at(1) ?? 0; }}"
        );
        accepted(&outputs(&helpers, "pick(s.visible)"));
        let d = refused(&outputs(&helpers, "pick(s.secret)"), "D18");
        assert!(d.message.contains("secret"), "{body}: {d:?}");
    }
}

#[test]
fn a_case_does_not_depend_on_what_another_one_reads() {
    for body in switches("n = s.secret; break;", "s.visible = n; break;") {
        let body = format!("let n = 0; {body}");
        let (compiled, _) = accepted(&handler_with(STEP, &body));
        let [write] = compiled.flows.as_slice() else {
            panic!("{body}: {:?}", compiled.flows)
        };
        let reads = write.value.iter().chain(&write.branch);
        assert!(
            reads.clone().all(|read| read.read != "secret"),
            "{body}: {write:?}"
        );
    }
    // After the `switch`, `n` can have either value.
    for body in switches("n = s.secret; break;", "break;") {
        let body = format!("let n = 0; {body} s.visible = n;");
        undecided(&handler_with(STEP, &body));
    }
    for body in switches("n = s.secret; break;", "n = s.secret; break;") {
        let body = format!("let n = 0; {body}\ns.visible = n;");
        let d = refused(&handler_with(STEP, &body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("value reads secret"), "{body} {d:?}");
    }
}

#[test]
fn code_after_a_block_that_ends_the_function_is_refused() {
    for body in [
        "{ return 1; }\nreturn 2;",
        "{ { return 1; } }\nreturn 2;",
        "{ return 1;\nreturn 2; }",
        "throw new Error('no');\nreturn 2;",
    ] {
        let helpers = format!("function f(): number {{ {body} }}");
        let d = refused(&handler_with(&helpers, "s.visible = f();"), "PLAN-61");
        assert_eq!((d.line, d.column), (4, 1), "{body} {d:?}");
        assert!(d.message.contains("unreachable statement"), "{d:?}");
    }
}

#[test]
fn code_after_the_end_of_a_case_is_refused() {
    for body in switches("break;\ns.visible = 1;", "break;") {
        let d = refused(&handler_with(STEP, &body), "PLAN-61");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("unreachable statement"), "{d:?}");
    }
}

/// Two outputs with different readers, where Bob may not read the secret.
fn outputs(helpers: &str, open: &str) -> CompileRequest {
    request(&format!(
        r#"import {{pattern, type Confidential, type Default, type PatternState}} from '@commonfabric/pattern-language';
type Alice = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "alice" }}];
type Bob = readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "bob" }}];
type State = {{ secret: Confidential<Default<number, 0>, Alice>; visible: Confidential<Default<number, 0>, Bob> }}; {helpers}
export default pattern<State, {{ own: Confidential<number, Alice>; open: Confidential<number, Bob> }}>((s: PatternState<State>) => ({{ own: pick(s.secret), open: {open} }}));"#
    ))
}

#[test]
fn a_result_keeps_the_readers_of_what_decided_it_wherever_it_is_used() {
    let step = "type Step = { kind: 'go' } | { kind: 'stop' }; function stepOf(n: number): Step { if (n > 0) return { kind: 'go' }; return { kind: 'stop' }; }";
    // Every function returns a number that names no input.
    for body in [
        "switch (n) { case 0: return 1; default: return 2; }",
        "switch (n) { case 0: return 1; } return 2;",
        "switch (n) { case 0: break; default: return 2; } return 1;",
        "switch (stepOf(n).kind) { case 'go': return 2; case 'stop': return 1; }",
        "switch (stepOf(n).kind) { case 'go': return 2; case 'stop': break; } return 1;",
        "let r = 1; switch (n) { case 0: break; default: r = 2; } return r;",
        "for (const x of [1, 2]) { switch (n) { case 0: return x; default: } } return 2;",
        "while (true) { switch (n) { case 0: return 1; default: return 2; } }",
        "if (n > 0) { return 2; } else { return 1; }",
    ] {
        let helpers = format!("{step} function pick(n: number): number {{ {body} }}");
        for place in [
            "pick(s.N)",
            "s.visible > 1 ? pick(s.N) : 0",
            "s.visible > 1 && pick(s.N) > 1 ? 1 : 0",
            "[1, 2].map(() => pick(s.N)).reduce((all, x) => all + x, 0)",
            "[1, 2].filter(() => pick(s.N) > 1).reduce((all, x) => all + x, 0)",
            "[1, 2].some(() => pick(s.N) > 1) ? 1 : 0",
            "[1, 2].reduce((all, x) => all + x * pick(s.N), 0)",
        ] {
            accepted(&outputs(&helpers, &place.replace("s.N", "s.visible")));
            let d = refused(&outputs(&helpers, &place.replace("s.N", "s.secret")), "D18");
            assert!(d.message.contains("secret"), "{body} {place}: {d:?}");
        }
    }
}

#[test]
fn an_assignment_is_refused_where_its_value_is_used() {
    for body in [
        "const a = [1, 2]; let i = 0;\nconst x = a.at(i++);",
        "let i = 0;\nif ((i = 3) > 2) s.visible = 1;",
        "let i = 0; let j = 0;\ni = j = 3;",
        "let i = 0;\nwhile (i++ < 3);",
        "let i = 0;\nfor (; (i += 1) < 3;);",
        "let i = 0;\ns.visible = i > 1 ? i++ : 0;",
        "let i = 0;\nconst all = [1].map((x) => i++);",
    ] {
        let d = refused(&handler(body), "PLAN-61");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(
            d.message.contains("write it on a line of its own"),
            "{body} {d:?}"
        );
    }
    for body in [
        "let i = 0; i++; ++i; i = 2; s.visible = i;",
        "for (let i = 0; i < 3; i++) s.visible = i;",
        "let n = 0; [1].forEach((x) => { n += x; }); s.visible = n;",
        "let n = 0; [1].forEach((x) => n++); s.visible = n;",
    ] {
        accepted(&handler(body));
    }
}

/// The last expression of a function can be a change. The function gives no
/// value then, and only a caller that needs one is refused.
#[test]
fn a_function_can_end_with_a_change() {
    let state = "s: PatternState<State>";
    for helpers in [
        format!("const act = ({state}) => s.visible = 3;"),
        format!("const act = ({state}) => {{ s.visible = 3; }};"),
        format!(
            "const act = ({state}) => {{ return void_(s); }}; const void_ = ({state}) => {{ s.visible = 3; }};"
        ),
        format!(
            "const act = ({state}) => set(s, 3); const set = ({state}, n: number) => s.visible = n;"
        ),
        format!(
            "const act = ({state}) => {{ if (s.gate) return set(s); s.visible = 1; }}; const set = ({state}) => {{ s.visible = 3; }};"
        ),
        format!("const act = ({state}) => {{ return s.visible = 3; }};"),
        format!("const act = function ({state}) {{ return s.visible = 3; }};"),
        format!(
            "const act = function ({state}) {{ return set(s, 3); }}; const set = function ({state}, n: number) {{ return s.visible = n; }};"
        ),
        format!(
            "const act = ({state}) => {{ return set(s, 3); }}; const set = ({state}, n: number) => s.visible = n;"
        ),
        format!(
            "const act = ({state}) => {{ const seen = new Set<number>(); [1, 2].forEach((n) => seen.add(n)); note(seen, 3); s.visible = seen.size; }}; const note = (seen: Set<number>, n: number) => seen.add(n);"
        ),
    ] {
        accepted(&handler_with(&helpers, "act(s);"));
        accepted(&handler_with(&helpers, "return act(s);"));
        accepted(&handler_with(
            &helpers,
            "if (s.gate) return act(s);\ns.out = 'a';",
        ));
    }
    let set = format!("const set = ({state}) => s.visible = 3;");
    let stored = format!("const set = function ({state}) {{ return s.visible = 3; }};");
    let number = format!("const set = ({state}): number => s.visible = 3;");
    for (helper, body) in [
        (&set, "const n = set(s);"),
        (&stored, "const n = set(s);"),
        (&number, "set(s);"),
    ] {
        let d = refused(&handler_with(helper, body), "PLAN-61");
        assert!(d.message.contains("gives no value here"), "{body} {d:?}");
    }
}

/// A field that admits `null` takes it in a function of one assignment too.
#[test]
fn a_function_can_end_with_an_assignment_of_null() {
    let source = "
import { handler, pattern, type PatternState } from '@commonfabric/pattern-language';
type State = { picked: string | null };
const pick = (s: PatternState<State>, id: string | null) => s.picked = id;
const drop = (s: PatternState<State>) => pick(s, null);
const choose = handler<{ id: string }, State>(({ id }, s) => {
  if (id === '') return drop(s);
  pick(s, id);
});
export default pattern((s: PatternState<State>) => ({ picked: s.picked, choose: choose(s) }));";
    accepted(&request(source));
}

/// The only expression of a function can be a query of another instance.
#[test]
fn a_function_can_end_with_a_query_of_another_instance() {
    for body in ["store.grep({ query })", "{ return store.grep({ query }); }"] {
        accepted(&request(&format!(
            "
import {{ type InstanceRef, pattern, type PatternState }} from '@commonfabric/pattern-language';
type Store = InstanceRef<{{ grep: (q: {{ query: string }}) => string[] }}>;
const find = (store: Store, query: string) => {body};
export default pattern((s: PatternState<{{ store: Store }}>) => ({{ found: find(s.store, 'a') }}));"
        )));
    }
}

/// The explanation of a handler and the check of its labels follow a change in
/// a `return` as they follow the same change in a statement.
#[test]
fn a_returned_change_depends_on_what_decided_it() {
    let clear = "const clear = (s: PatternState<State>) => s.out = 'a';";
    for stop in ["return clear(s);", "{ clear(s); return; }"] {
        let body = format!("if (s.secret > 0) {stop}");
        let d = refused(&handler_with(clear, &body), "D18");
        assert!(d.message.contains("reads secret"), "{body} {d:?}");
        let body = format!("if (s.gate) {stop}\ns.visible = 1;");
        let (compiled, _) = accepted(&handler_with(clear, &body));
        assert!(compiled.diagnostics.is_empty(), "{body}");
    }
    // The write does not follow the read of the secret on any path.
    for write in [
        "(s: PatternState<State>) => s.visible = 1",
        "(s: PatternState<State>) => { s.visible = 1; }",
    ] {
        let act = format!("const act = {write};");
        let body = "if (s.gate) return act(s);\nif (s.secret > 0) return;";
        let (compiled, _) = accepted(&handler_with(&act, body));
        assert!(
            compiled.diagnostics.is_empty(),
            "{write} {:?}",
            compiled.diagnostics
        );
    }
}

/// The answer of a verb comes from one place. A function has no such limit.
#[test]
fn a_handler_that_gives_a_value_returns_once() {
    for body in [
        "if (s.gate)\nreturn 3;\nreturn 4;",
        "if (s.gate)\nreturn;\nreturn s.visible;",
    ] {
        let d = refused(&handler(body), "PLAN-61");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("move the statements"), "{body} {d:?}");
    }
    let work = "function work(s: PatternState<State>): number | undefined { if (s.gate) return; s.visible = 1; return s.visible; }";
    accepted(&handler_with(work, "return work(s);"));
    accepted(&handler("if (s.gate) return;\ns.visible = 1;"));
}

/// Each body runs for a row of the collection that it can remove.
#[test]
fn a_case_carries_a_removal_only_to_the_code_that_follows_it() {
    accepted(&removal(
        "",
        "switch (name) { case 'a': s.items.remove(it); return; case 'b': s.items.remove(it); break; default: s.log.push({ text: it.name }); }",
    ));
    for body in [
        "switch (name) { case 'a': s.items.remove(it); break; default: }\ns.log.push({ text: it.name });",
        "switch (name) { case 'a': s.items.remove(it);\ns.log.push({ text: it.name }); }",
        "switch (name) { default: case 'a': break; case 'b': s.items.remove(it); break; case 'c': }\ns.log.push({ text: it.name });",
        "switch (name) { case 'b': break; default: s.items.remove(it); }\ns.log.push({ text: it.name });",
    ] {
        let d = refused(&removal("", body), "LANG-44");
        assert_eq!(d.line, 9, "{body} {d:?}");
    }
    // The test of a case removes the row.
    let drop = "function drop(s: PatternState<Pick<State, 'items'>>, item: Item): string { s.items.remove(item); return 'q'; }";
    for body in [
        "switch (name) { case drop(s, it): break; default: }\ns.log.push({ text: it.name });",
        "switch (name) { case 'b': case drop(s, it): break; default: }\ns.log.push({ text: it.name });",
    ] {
        let d = refused(&removal(drop, body), "LANG-44");
        assert_eq!(d.line, 9, "{body} {d:?}");
    }
}

/// Moving work to a later event takes `once`, and the error says so.
#[test]
fn a_handler_that_calls_a_handler_of_its_pattern_is_told_what_to_write() {
    let source = |body: &str| {
        request(&format!(
            "import {{ handler, pattern, type Default, type PatternState }} from '@commonfabric/pattern-language';
type State = {{ count: Default<number, 0> }};
const add = handler<{{ by: number }}, State>(({{ by }}, s) => {{ s.count += by; }});
const twice = handler<void, State>((_, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ count: s.count, add: add(s), twice: twice(s) }}));"
        ))
    };
    accepted(&source("s.count += 2;"));
    let error = refused(&source("add(s)({ by: 1 });"), "LANG-41");
    assert_eq!(error.line, 4);
    for way in ["to a function", "`once`"] {
        assert!(error.message.contains(way), "{error:?}");
    }
}
