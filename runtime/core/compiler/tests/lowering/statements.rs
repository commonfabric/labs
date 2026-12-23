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

#[test]
fn a_public_write_in_a_case_depends_on_the_value_of_the_switch() {
    for body in [
        "switch (s.secret) { case 1:\ns.visible = 1; }",
        "switch (s.secret) { case 1: break; default:\ns.visible = 1; }",
        "switch (s.secret) { case 1: case 2: break; case 3:\ns.visible = 1; }",
        // A case is reached only where the tests before it failed.
        "switch (s.visible) { case s.secret: break; case 3:\ns.visible = 1; }",
        "switch (s.visible) { case s.secret: break; default:\ns.visible = 1; }",
        "switch (s.visible) { default: case 2:\ns.visible = 1; break; case s.secret: break; }",
    ] {
        let d = refused(&handler(body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("reads secret"), "{body} {d:?}");
    }
}

#[test]
fn a_public_write_after_a_switch_depends_on_what_its_cases_read() {
    for one in [
        "if (s.secret > 0) return; break;",
        "if (s.secret > 0) throw new Error('no'); break;",
        "if (s.secret > 0) { return; } else { break; }",
    ] {
        for body in switches(one, "break;") {
            let d = refused(
                &handler_with(STEP, &format!("{body}\ns.visible = 1;")),
                "D18",
            );
            assert_eq!(d.line, 6, "{body} {d:?}");
            assert!(d.message.contains("reads secret"), "{body} {d:?}");
        }
    }
    // The jump leaves the loop around the `switch`.
    for body in switches("if (s.secret > 0) continue; break;", "break;") {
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
fn a_value_that_a_case_returns_carries_what_decided_it() {
    for cases in switches("if (s.secret > 0) return 1; break;", "break;") {
        let helpers = format!(
            "{STEP} function pick(s: PatternState<Pick<State, 'secret' | 'out' | 'gate'>>): number {{ {cases} return 1; }}"
        );
        let d = refused(&handler_with(&helpers, "s.visible = pick(s);"), "D18");
        assert!(d.message.contains("reads secret"), "{cases} {d:?}");
    }
    // The end that `undefined` stands for depends on the earlier `return` too.
    let helpers = "function pick(s: PatternState<Pick<State, 'secret'>>): number | undefined { switch (s.secret) { case 1: return 1; } }";
    let d = refused(&handler_with(helpers, "s.visible = pick(s) ?? 1;"), "D18");
    assert!(d.message.contains("reads secret"), "{d:?}");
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
        let body = format!("let n = 0; {body}\ns.visible = n;");
        let d = refused(&handler_with(STEP, &body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("value reads secret"), "{body} {d:?}");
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
pub(super) fn outputs(helpers: &str, open: &str) -> CompileRequest {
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
    ] {
        let d = refused(&removal("", body), "LANG-44");
        assert_eq!(d.line, 9, "{body} {d:?}");
    }
}
