//! Local arrays and records: reads by index, changes in place, destructuring
//! and spread.

use super::*;

fn source(body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ text: Default<string, "">; size: Default<number, 0>; texts: Default<string[], []>; nums: Default<number[], []> }};
type Event = {{ xs: string[]; ns: number[]; os: {{ k: string; v?: number }}[]; ls: string[][]; i: number; o?: string; t: string }};
const load = handler<Event, State>(({{ xs, ns, os, ls, i, o, t }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ text: s.text, size: s.size, texts: s.texts, nums: s.nums, load: load(s) }}));"#
    ))
}

#[test]
fn local_arrays_and_records_compile_as_typescript_writes_them() {
    for body in [
        r#"s.text = xs[0] ?? "";"#,
        r#"s.text = xs[i]?.trim() ?? xs[i + 1]?.length.toString() ?? "";"#,
        r#"s.text = os[i]?.k ?? ls[0]?.[i] ?? "";"#,
        "const x = xs[i]; if (x) s.text = x.trim();",
        "const x = os[i]; if (x !== undefined) s.text = x.k;",
        r#"const [a, , b = "x"] = xs; s.text = (a ?? "") + b;"#,
        "const [a, ...rest] = xs; if (a) s.texts = rest;",
        r#"const { b = "x" } = { b: o }; s.text = b;"#,
        r#"const v = { a: 1, b: "x" }; const { a, ...rest } = v; s.text = rest.b + String(a);"#,
        r#"const v = { a: 1, b: "x" }; const w = { ...v, a: 2 }; s.size = w.a;"#,
        r#"const v = { a: 1, b: 2 }; s.texts = Object.keys(v); s.nums = Object.values(v);"#,
        "for (const [k, x] of Object.entries({ a: 1, b: 2 })) s.text += k + String(x);",
        r#"const a = xs.slice(); a[0] = "x"; a[a.length] = "y"; a[i] ??= "z"; s.texts = a;"#,
        r#"const a = xs.slice(); s.text = (a.pop() ?? "") + (a.shift() ?? ""); s.texts = a;"#,
        r#"const a = [...xs]; s.size = a.unshift("a", "b"); s.texts = a.splice(1, 2, "c");"#,
        "const a = xs.slice(); a.sort(); a.reverse(); s.texts = a;",
        r#"const a = ns.slice(); a.sort((x, y) => x - y); a.fill(0, 1); s.nums = a;"#,
        "const a = os.slice(); a.sort((x, y) => (x.v ?? 0) - (y.v ?? 0)); s.texts = a.map((x) => x.k);",
        r#"const a = xs.slice(); a.push("a", ...xs, ...a); s.texts = a;"#,
        "s.size = Math.max(0, ...ns, i) + Math.min(...ns);",
        r#"const m = new Map<string, number>([["a", 1], ["b", 2]]); s.size = m.size;"#,
        "const m = new Map(xs.map((x, n) => [x, n] as const)); s.size = m.size;",
        "const v = Object.assign({ a: 1, b: o }, { a: i }); s.size = v.a;",
        "Object.assign(s, { text: t, size: s.size + 1 });",
        "Object.assign(s, { size: i, ...{ text: o } });",
        "while (o && xs.length && s.size < 3) s.size += o.length;",
        "const queue = ls.slice(); while (queue.length && s.size < i) s.size += queue.shift()?.length ?? 0;",
        "let x = o; x ??= t; s.text = x; let y = i; y ||= 2; y &&= 3; s.size = y;",
    ] {
        accepted(&source(body));
    }
}

#[test]
fn an_element_that_can_be_absent_and_a_borrowed_array_name_the_way_out() {
    const ABSENT: &str = "The value can be undefined here. Put it into a `const` and test that";
    const COPY: &str = "Copy another one first, as in `const copy = xs.slice()`";
    for (body, reason) in [
        ("s.text = xs[0];", ABSENT),
        ("s.text = xs[0].trim();", ABSENT),
        ("s.size = os[i].v ?? 0;", ABSENT),
        ("s.size = ns[i] + 1;", ABSENT),
        ("if (xs[i]) s.text = xs[i];", ABSENT),
        ("const a = ns.slice(); a[i] += 1; s.nums = a;", ABSENT),
        ("const a = ns.slice(); a[i]++; s.nums = a;", ABSENT),
        ("s.text = o!;", "nothing checks `!`"),
        ("s.text = xs[0]!;", "nothing checks `!`"),
        ("xs.sort();", COPY),
        ("s.texts.pop();", COPY),
        (r#"xs[0] = "x";"#, COPY),
        (r#"s.texts[0] = "x";"#, COPY),
        (
            "const v = { a: 1 }; Object.assign(v, { a: 2 });",
            "For a record, write a new one, as in `{ ...record, ...patch }`",
        ),
        (
            "const v = { a: 1 }; const w = Object.assign(v, { a: 2 }); s.size = w.a;",
            "as a statement of its own",
        ),
        ("Object.assign(s, { text: o });", ABSENT),
        (
            "s.size = Math.hypot(...ns);",
            "only `Math.min`, `Math.max` and `push` take a list",
        ),
    ] {
        let CompileResponse::Rejected(found) = parity(&source(body)) else {
            panic!("compiled: {body}");
        };
        assert!(found[0].message.contains(reason), "{body}: {found:?}");
        assert_eq!(found[0].line, 4, "{body}: {found:?}");
    }
}
