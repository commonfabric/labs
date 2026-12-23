//! Checks which reads the compiler attributes to a change of a local array,
//! and which changes it refuses.

use super::loops::handler;
use super::statements::outputs;
use super::*;

#[test]
fn a_changed_array_keeps_the_readers_of_every_argument_wherever_it_is_used() {
    for body in [
        // The index decides which element is read or replaced.
        "const a = [1, 2, 3]; return a[n] ?? 0;",
        "const a = [1, 2, 3]; a[n] = 9; return a[0] ?? 0;",
        "const a = [1, 2, 3]; a[n] = 9; return a.length;",
        "const a = [1, 2, 3]; if (n < 3) a[n] = 9; return a[0] ?? 0;",
        "const a = [1, 2, 3]; a[0] = n; return a[0] ?? 0;",
        "return 'abc'[n] === 'a' ? 1 : 0;",
        // What follows runs only if the array has the index.
        "const a = [1, 2, 3]; a[n] = 9; return 1;",
        "const a = [1, 2]; a.splice(n, 1); return a.length;",
        "const a = [1, 2]; a.splice(0, 1, n); return a[0] ?? 0;",
        "const a = [1, 2]; return a.splice(0, n).length;",
        "const a = [1, 2]; a.unshift(n); return a[0] ?? 0;",
        "const a = [1, 2]; a.fill(n); return a[1] ?? 0;",
        "const a = [1, 2]; a.fill(0, n); return a[1] ?? 0;",
        "const a = [1, 2]; if (n > 0) a.pop(); return a.length;",
        "const a = [1, 2]; return (n > 0 ? a.pop() : a.shift()) ?? 0;",
        "const a = [2, 1]; if (n > 0) a.sort((x, y) => x - y); return a[0] ?? 0;",
        "const a = [n, 1]; a.reverse(); return a[0] ?? 0;",
        "const a = [n]; return a.pop() ?? 0;",
        "const a = [n]; return a.shift() ?? 0;",
        // Two names for one array.
        "const a = [1]; const b = a; b[0] = n; return a[0] ?? 0;",
        "const a = [1]; const b = a.reverse(); b.push(n); return a[1] ?? 0;",
        "const a = [1]; const b = a.sort((x, y) => x - y); b.push(n); return a[1] ?? 0;",
        "const a = [1]; const b = a.fill(2); b.push(n); return a[1] ?? 0;",
        // An array in another one is the same array after it is taken out.
        "const x = [1]; const m = [x]; const r = m[0]; if (r !== undefined) r[0] = n; return x[0] ?? 0;",
        "const x = [1]; const m = [x]; const r = m[0]; if (r === undefined) return 0; r.reverse().push(n); return x.length;",
        "const m = [[n]]; const r = m[0]; if (r === undefined) return 0; let sum = 0; for (const y of r) sum += y; return sum;",
        "const m = [[n]]; const r = m[0]; if (r === undefined) return 0; return [...r, 1].length;",
        "const m = [[1], [2]]; const r = m[0] ?? [0]; r[0] = n; return m[0]?.[0] ?? 0;",
        "const x = [n]; const m = [[1]]; m[0] = x; return m[0]?.[0] ?? 0;",
        "const x = [1]; const m = [[1]]; m[0] = x; x.push(n); return m[0]?.length ?? 0;",
        "const x = [1]; const m = [x]; const r = m.pop(); if (r !== undefined) r.push(n); return x.length;",
        "const x = [1]; const m = [x]; const r = m.shift(); if (r !== undefined) r.push(n); return x.length;",
        "const x = [1]; const m = [x]; const r = m.splice(0, 1); for (const y of r) y.push(n); return x.length;",
        "const x = [1]; const m = [[2]]; m.splice(0, 1, x); for (const y of m) y.push(n); return x.length;",
        "const x = [1]; const m = [[2]]; m.unshift(x); for (const y of m) y.push(n); return x.length;",
        "const x = [1]; const m = [[2]]; m.fill(x); for (const y of m) y.push(n); return x.length;",
        "const x = [1]; const m = [x]; m.sort((p, q) => p.length - q.length); for (const y of m) y.push(n); return x.length;",
        "const x = [1]; const m = [x]; m.reverse(); for (const y of m) y.push(n); return x.length;",
    ] {
        let helpers = format!("function pick(n: number): number {{ {body} }}");
        for place in [
            "pick(s.N)",
            "s.visible > 1 ? pick(s.N) : 0",
            "s.visible > 1 && pick(s.N) > 1 ? 1 : 0",
            "[1, 2].map(() => pick(s.N)).reduce((all, x) => all + x, 0)",
            "[1, 2].some(() => pick(s.N) > 1) ? 1 : 0",
        ] {
            accepted(&outputs(&helpers, &place.replace("s.N", "s.visible")));
            refused(&outputs(&helpers, &place.replace("s.N", "s.secret")), "D18");
        }
    }
}

#[test]
fn a_public_write_depends_on_the_array_it_reads() {
    for body in [
        "const a = [0, 0]; a[s.secret] = 1;\ns.visible = a[0] ?? 0;",
        "const a = [0, 0]; a[s.secret] = 1;\ns.visible = 1;",
        "const a = [0, 0]; a.splice(s.secret, 1);\ns.visible = a.length;",
        "const a = [0, 0]; const n = a[s.secret];\nif (n !== undefined) s.visible = 1;",
        "const a = [s.secret]; const n = a.pop();\ns.visible = n ?? 0;",
    ] {
        let d = refused(&handler(body), "D18");
        assert_eq!(d.line, 6, "{body} {d:?}");
        assert!(d.message.contains("secret"), "{body} {d:?}");
    }
    accepted(&handler(
        "const a = [0, 0]; a[1] = s.visible; a.pop(); a.unshift(1); s.visible = a[1] ?? 0;",
    ));
}

#[test]
fn an_array_that_is_not_local_is_not_changed() {
    let source = |body: &str| {
        request(&format!(
            r#"import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
type State = {{ list: Default<number[], []>; n: Default<number, 0> }};
const run = handler<{{ given: number[] }}, State>(({{ given }}, s) => {{
{body}
}});
export default pattern((s: PatternState<State>) => ({{ n: s.n, run: run(s) }}));"#
        ))
    };
    for (body, message) in [
        ("s.list.pop();", "local array"),
        ("s.list.splice(0, 1);", "local array"),
        ("s.list.reverse();", "local array"),
        ("s.list[0] = 1;", "local array"),
        ("given.shift();", ""),
        ("given[0] = 1;", ""),
        ("const a = [1]; a[0] += 1;", "no element at this index"),
        ("const a = [1]; a[0]++;", "no element at this index"),
        ("const a: readonly number[] = [1]; a.pop();", ""),
        ("const a: readonly number[] = [1]; a[0] = 1;", ""),
        ("const a: [number, number] = [1, 2]; a[s.n] = 1;", ""),
        ("const t = 'abc'; t[0] = 'x';", ""),
    ] {
        let CompileResponse::Rejected(errors) = parity(&source(body)) else {
            panic!("accepted {body}")
        };
        assert_eq!(errors[0].line, 4, "{body} {errors:?}");
        assert!(errors[0].message.contains(message), "{body} {errors:?}");
    }
    // A copy is local.
    accepted(&source(
        "const a = s.list.slice(); a.pop(); a[0] = 1; s.list = a; s.n = given.toReversed()[0] ?? 0;",
    ));
}
