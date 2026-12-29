//! Local arrays and records: reads by index, changes in place, destructuring
//! and spread.

use super::*;

fn source(body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ text: Default<string, "">; size: Default<number, 0>; texts: Default<string[], []>; nums: Default<number[], []> }};
type Event = {{ xs: string[]; ns: number[]; os: {{ k: string; v?: number }}[]; ls: string[][]; i: number; o?: string; t: string }};
const drop = (list: number[]): number => list.pop() ?? 0;
const load = handler<Event, State>(({{ xs, ns, os, ls, i, o, t }}, s) => {{ {body} }});
interface Group {{ n: number; l: number[] }}
export default pattern((s: PatternState<State>) => ({{ text: s.text, size: s.size, texts: s.texts, nums: s.nums, load: load(s) }}));"#
    ))
}

#[test]
fn local_arrays_and_records_compile_as_typescript_writes_them() {
    for body in [
        r#"s.text = xs[0] ?? "";"#,
        r#"s.size = xs[i]?.length ?? 0; s.text = xs[i + 1] ?? "";"#,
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
        "const r = { v: ns[i] }; const a = ns.slice(); if (r.v) { a[0] = r.v; a.push(r.v); } s.nums = a;",
        "for (const [n, x] of xs.entries()) if (n === i) s.text = x;",
        "const a = ns.slice(); for (const x of a) if (x === i) a.splice(0, 1); s.nums = a;",
        "const a = ns.slice(), b = ns.slice(); a.forEach((x) => { a.push(x); b.pop(); }); s.nums = b;",
        r#"const e = os[0]; if (e) s.text = { ...e, v: 3, k: "x" }.k;"#,
        "for (const e of os.slice()) s.size += Object.keys(e).length;",
        "const [a, b = a] = [ns.length, 2]; s.size = a + b;",
        "const [a, [b, c]] = [t, [1, true]]; s.text = c ? a : `${b}`;",
        r#"s["size"] += 1; s["size"]++;"#,
        "const a = ns.slice(); a.forEach((x) => { if (x === i) a.splice(0, 0, 9); }); s.nums = a;",
        "const m = new Map<string, number[]>(); const g = m.get(t) || []; g.push(i); s.nums = g;",
        "const m = new Map<string, { n: number; l: number[] }>(); const g = m.get(t) ?? { n: 0, l: [] }; g.l.push(i); s.nums = g.l;",
        "const m = new Map<string, Group>(); const g = m.get(t) ?? { n: 0, l: [] }; g.l.push(i); m.set(t, g); s.nums = g.l;",
        "const m = new Map<string, number[][]>(); const g = m.get(t) ?? [[]]; g.push(ns); s.nums = g[0] ?? [];",
        // The other side of `??` types no list that has a type of its own.
        "const m = new Map<string, { l: number[] }>(); const g = m.get(t) ?? { l: [] as number[], fresh: true }; s.nums = g.l;",
        "const g: number[][] = JSON.parse(t); g.push(ns); const f = (g[0] ?? []).slice(); f.push(1); s.nums = f;",
    ] {
        accepted(&source(body));
    }
}

/// A group that is the value of some row has a first row (LANG-128). A group
/// from elsewhere may have none.
#[test]
fn the_first_row_of_a_group_is_there_if_the_rows_name_the_groups() {
    let compile = |groups: &str, first: &str| {
        parity(&request(&format!(
            r#"import {{ pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
interface Row {{ topic: string; at: number }}
interface State {{ rows: Default<Row[], []>; others: Default<Row[], []> }}
const newest = (a: Row, b: Row) => b.at - a.at;
export default pattern(({{ rows, others }}: PatternState<State>) => {{
  const topics = {groups};
  return {{ topics, size: others.length, first: topics.map((topic) => {first}) }};
}});"#
        )))
    };
    let topics = "[...new Set(rows.map((row) => row.topic))]";
    let first = |test: &str| format!("rows.filter((row) => {test}).toSorted(newest)[0]");
    for (groups, test) in [
        (topics, "row.topic === topic"),
        (topics, "topic === row.topic"),
        (
            "[...new Set(rows.map((row) => row.at))]",
            "row.at === topic",
        ),
    ] {
        let response = compile(groups, &first(test));
        assert!(
            matches!(
                &response,
                CompileResponse::Analyzed {
                    executable: Some(_),
                    ..
                }
            ),
            "{response:?}"
        );
    }
    for (groups, first) in [
        (
            "[...new Set(others.map((row) => row.topic))]",
            first("row.topic === topic"),
        ),
        (topics, first("row.topic !== topic")),
        (topics, first("row.topic === topic").replace("[0]", "[1]")),
    ] {
        let CompileResponse::Rejected(found) = compile(groups, &first) else {
            panic!("compiled: {groups} {first}");
        };
        assert!(
            found[0]
                .message
                .contains("requires a value for each element"),
            "{groups} {first}: {found:?}"
        );
    }
}

#[test]
fn an_element_that_can_be_absent_and_a_borrowed_array_name_the_way_out() {
    const ABSENT: &str = "The value can be undefined here. Put it into a `const` and test that";
    const COPY: &str = "start with `const copy = xs.slice()`";
    const TAKEN: &str =
        "This callback takes elements out of the array that the method goes through";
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
            "const g: number[][] = JSON.parse(t); const f = g[0]; if (f) f.push(3);",
            COPY,
        ),
        (
            "const a = ns.slice(); a.forEach((x) => { if (x === 2) a.shift(); });",
            TAKEN,
        ),
        (
            "const a = ns.slice(); a.forEach((x) => { a.splice(0, x, 9); });",
            TAKEN,
        ),
        (
            "const a = ns.slice(); const b = a; s.nums = a.map((x) => x + (b.pop() ?? 0));",
            TAKEN,
        ),
        (
            "const a = ns.slice(); s.nums = a.filter((x) => drop(a) > x);",
            TAKEN,
        ),
        (
            "const a = ns.slice(); const [p = a.push(8), q = 5] = a; s.size = p + q;",
            "This default changes the array that the pattern takes apart",
        ),
        (
            "const v = { a: 1 }; Object.assign(v, { a: 2 });",
            "For a record, write a new one, as in `{ ...record, ...patch }`",
        ),
        (
            "const v = { a: 1 }; const w = Object.assign(v, { a: 2 }); s.size = w.a;",
            "as a statement of its own",
        ),
        (
            "const v = { a: 1 }; v.a = 2;",
            "A record cannot be changed. Assign a new one",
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
        assert_eq!(found[0].line, 5, "{body}: {found:?}");
    }
}

/// A helper can add a group that no row has. The checker sees only the call.
#[test]
fn a_list_of_groups_that_changed_has_no_certain_first_row() {
    let compile = |change: &str, first: &str| {
        parity(&request(&format!(
            r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
interface Row {{ topic: string; at: number }}
interface State {{ rows: Default<Row[], []>; text: Default<string, ""> }}
const add = (list: string[]): number => list.push("w");
const run = handler<{{ t: string }}, State>(({{ t }}, s) => {{
  const topics = [...new Set(s.rows.map((row) => row.topic))];
  {change}
  s.text = t + topics.map((topic) => s.rows.filter((row) => row.topic === topic).toSorted((a, b) => b.at - a.at){first}).map((row) => row?.topic ?? "none").join();
}});
export default pattern((s: PatternState<State>) => ({{ text: s.text, run: run(s) }}));"#
        )))
    };
    for (change, first) in [("", "[0]"), ("add(topics);", ".at(0)")] {
        let response = compile(change, first);
        assert!(
            matches!(
                &response,
                CompileResponse::Analyzed {
                    executable: Some(_),
                    ..
                }
            ),
            "{change} {first}: {response:?}"
        );
    }
    for change in ["add(topics);", "const other = topics; add(other);"] {
        let CompileResponse::Rejected(found) = compile(change, "[0]") else {
            panic!("compiled: {change}");
        };
        assert_eq!(found[0].rule, "LANG-128", "{change}: {found:?}");
    }
}

#[test]
fn a_view_calls_a_helper_that_changes_its_own_arrays() {
    let compile = |body: &str| {
        parity(&request(&format!(
            r#"import {{ pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
interface Row {{ a?: number; b: number }}
type State = {{ nums: Default<number[], []> }};
const add = (r: {{ l: number[] }}): number => r.l.push(1);
const count = (nums: number[]): number => {{ {body} }};
export default pattern((s: PatternState<State>) => ({{ count: count(s.nums) }}));"#
        )))
    };
    for body in [
        "const a = nums.slice(), b = [1]; (a.length > 1 ? a : b).push(3); return b.length;",
        "const g = [nums.slice()], b = [1]; (g[0] ?? b).push(3); return b.length;",
        "const r: Row = { b: 1 }; return Object.values(r).length + { ...r, a: 3 }.a;",
    ] {
        let response = compile(body);
        assert!(
            matches!(
                &response,
                CompileResponse::Analyzed {
                    executable: Some(_),
                    ..
                }
            ),
            "{body}: {response:?}"
        );
    }
    let CompileResponse::Rejected(found) = compile("return add({ l: nums.slice() });") else {
        panic!("compiled a change inside a parameter");
    };
    assert!(
        found[0]
            .message
            .contains("changes an array inside one of its parameters"),
        "{found:?}"
    );
}
