//! Parameters that a call can leave out, and records that leave out optional
//! fields.

use super::*;

fn source(declarations: &str, body: &str) -> CompileRequest {
    request(&format!(
        r#"import {{ handler, pattern, type PatternState, type Confidential, type Default }} from '@commonfabric/pattern-language';
type Team = readonly [{{ type: 'https://commonfabric.org/cfc/atom/User'; subject: 'alice' }}];
type State = {{ secret: Confidential<number, Team>; text: Default<string, "">; size: Default<number, 0>; nums: Default<number[], []> }};
type Event = {{ xs: string[]; ns: number[]; i: number; o?: string; t: string }};
{declarations}
const load = handler<Event, State>(({{ xs, ns, i, o, t }}, s) => {{ {body} }});
export default pattern((s: PatternState<State>) => ({{ text: s.text, size: s.size, nums: s.nums, load: load(s) }}));"#
    ))
}

fn problem(declarations: &str, body: &str) -> Diagnostic {
    let CompileResponse::Rejected(found) = parity(&source(declarations, body)) else {
        panic!("compiled: {declarations} {body}");
    };
    found.into_iter().next().unwrap()
}

#[test]
fn a_call_can_leave_out_the_last_arguments_that_admit_undefined() {
    let mut refused = vec![];
    for (declarations, body) in [
        (
            "const name = (t: string, size = 10, unit?: string) => `${t}${size}${unit ?? \"\"}`;",
            "s.text = name(t) + name(t, i) + name(t, undefined, o);",
        ),
        (
            "const area = (w: number, h = w) => w * h;",
            "s.size = area(i) + area(i, 2);",
        ),
        (
            "const kind = (k: \"a\" | \"b\" = \"a\") => k === \"a\" ? 1 : 2;",
            "s.size = kind() + kind(\"b\") + kind(i > 1 ? \"b\" : undefined);",
        ),
        (
            "",
            "const base = xs.length; const add = (n: number, by = base) => n + by; s.size = add(1) + add(1, 2);",
        ),
        ("", "s.nums = [i, undefined].map((x = 3) => x);"),
        (
            "type Bag = { name?: string; items: readonly { size: number; note?: string }[] }; \
             const total = (bag: Bag) => (bag.name ?? \"\").length + bag.items.length;",
            "const bag = { items: [{ size: 1 }] }; s.size = total(bag);",
        ),
        (
            "type Shape = { kind: \"dot\"; label?: string } | { kind: \"box\"; side: number }; \
             const side = (shape: Shape) => shape.kind === \"box\" ? shape.side : (shape.label ?? \"\").length;",
            "s.size = side({ kind: \"dot\" }) + side({ kind: \"box\", side: 2 });",
        ),
        (
            "type Row = { note?: string; size?: number }; \
             const size = (row?: Row) => { const r = row ?? {}; return r.size ?? 0; }; \
             const note = (row: Row = {}) => row.note ?? \"\"; \
             const both = (row?: Row) => { const r: Row = row || { size: 3 }; return `${r.note ?? \"\"}${r.size ?? 0}`; };",
            "s.size = size() + size({ note: t }); s.text = `${note()}${note({ size: 1 })}${both()}${both({ note: t })}`;",
        ),
    ] {
        if let CompileResponse::Rejected(found) = parity(&source(declarations, body)) {
            refused.push(format!("{declarations} {body}: {found:?}"));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

const ROW: &str = "type Row = { size: number; note?: string }; type Box = { a: Row; b?: string }; \
     const note = (row: Row) => row.note ?? \"\"; const deep = (box: Box) => box.a.note ?? \"\"; \
     const notes = (rows: readonly Row[]) => rows.map(note).join();";

/// The compiler sees which fields a record has that is written in place, or that
/// a constant without a declared type holds.
#[test]
fn a_record_that_the_compiler_sees_can_leave_out_optional_fields() {
    let mut refused = vec![];
    for (declarations, body) in [
        (
            "",
            "s.text = note({ size: 1 }) + deep({ a: { size: 1 } }) + notes([{ size: 1 }, row]);",
        ),
        (
            "",
            "const plain = { size: 1 }; s.text = note(plain) + deep({ a: plain }) + notes([plain, row]);",
        ),
        (
            "",
            "const box = { a: { size: 1 } }; s.text = deep(box) + deep({ ...box }) + note({ ...box.a, size: 2 });",
        ),
        (
            "",
            "const plain = { size: 1 }; const other = plain; s.text = note(other) + note({ ...plain }) + note((plain));",
        ),
        ("const plain = { size: 1 };", "s.text = note(plain);"),
        (
            "",
            "const plain = { size: 1 }; const typed: Row = plain; const list: Row[] = [plain]; list.push(plain); \
              s.text = note(typed) + list.map(note).join();",
        ),
        (
            "",
            "const chosen = i > 1 ? { size: 1 } : undefined; const none = i > 1 ? { size: 1 } : null; \
              const either = (one?: Row, two: Row | null = null) => (one?.note ?? \"\") + (two === null ? \"\" : note(two)); \
              s.text = either(chosen) + either(undefined, none);",
        ),
        // A choice with a wider record.
        (
            "",
            "const plain = { size: 1 }; const noted = { note: t, size: 1 }; \
              s.text = note(i > 1 ? { size: i } : row) + note(i > 1 ? row : plain) + note(i > 1 ? plain : row) \
                + note(i > 1 ? { size: i } : { note: t, size: 1 }) + note(i > 1 ? plain : noted);",
        ),
        (
            "const pick = (row?: Row) => { const plain = { size: 1 }; return note(row ?? plain); }; \
          const or = (row?: Row) => row || { size: 1 }; const other = (row?: Row): Row => { const plain = { size: 1 }; return row || plain; }; \
          const early = (row: Row, now: boolean) => { if (now) return row; return { size: 1 }; }; \
          const typed = (row: Row, now: boolean): Row => { const plain = { size: 1 }; if (now) return plain; return row; };",
            "s.text = pick(row) + pick() + note(or(row)) + note(other(row)) + note(early(row, i > 1)) + note(typed(row, i > 1));",
        ),
        // The type of the choice names the field, at any depth, as in TypeScript.
        (
            "const pick = (first: boolean, row: Row) => { if (first) return { a: { size: 1 } }; return { a: row }; };",
            "const list = [{ size: 1 }, row]; const back = [row, { size: 1 }]; const boxes = [{ a: { size: 1 } }, { a: row }]; \
          const three = i > 1 ? { a: { b: { size: 1 } } } : { a: { b: row } }; \
          const either = i > 1 ? { a: i > 2 ? { size: 1 } : { size: 2 } } : { a: row }; \
          const lists = i > 1 ? { rows: [{ size: 1 }] } : { rows: [row] }; \
          s.text = (list[0]?.note ?? \"\") + (back[0]?.note ?? \"\") + boxes.map((x) => x.a.note ?? \"\").join() \
            + (three.a.b.note ?? \"\") + (either.a.note ?? \"\") + (lists.rows[0]?.note ?? \"\") + (pick(i > 1, row).a.note ?? \"\") \
            + ns.map((n) => n > 1 ? { a: { size: n } } : { a: row }).map((x) => x.a.note ?? \"\").join();",
        ),
        (
            "",
            "const maybe: Row | null = i > 3 ? { size: 1, note: t } : null; \
              const either = i > 2 ? { a: i > 1 ? null : { size: 1 } } : { a: maybe }; s.text = either.a?.note ?? \"\";",
        ),
        (
            "",
            "const plain = { size: 2 }; const c: { a: Row } = i > 1 ? { a: plain } : { a: row }; s.text = c.a.note ?? \"\";",
        ),
        // The value of a field is not copied with the record.
        (
            "type Nums = { nums: number[]; note?: string }; \
          const grow = (box: Nums): number => { box.nums.push(4); return box.nums.length; };",
            "const own = [1]; const box = { nums: own }; s.size = grow(box); s.nums = own;",
        ),
        (
            "",
            "s.text = [undefined, { size: 1, note: t }].map((row: Row = { size: 0 }) => row.note ?? \"\").join(); \
              s.nums = [i > 1 ? 1 : undefined].map((x = 9) => x);",
        ),
        (
            "type Kind = \"a\" | \"b\"; \
          const name = (n: number, t = n > 2 ? \"big\" : \"small\") => t; \
          const only = (kind: Kind) => kind === \"a\" ? 1 : 2; \
          const both = (kind: Kind, other = kind) => only(kind) + only(other);",
            "s.text = name(i) + name(i, t); s.size = both(\"a\") + both(\"a\", \"b\");",
        ),
        // A narrower type can name fewer fields than the record has. Nothing
        // reads the field where it is lost.
        (
            "const size = (r: { size: number }) => note(r);",
            "const more = { size: 2, note: t, color: \"red\" }; s.text = size(more);",
        ),
        (
            "",
            "const list: { size: number }[] = []; list.push({ ...row }); s.size = list.length; \
              s.nums = list.map((r) => r.size); s.text = list.map((r) => note({ ...r, note: \"z\" })).join();",
        ),
        (
            "const strip = (r: { size: number }) => ({ ...r, up: r.size + 1 });",
            "const box = { best: strip(row) }; const out: { size: number; up: number }[] = []; out.push(strip(row)); \
          let best = strip({ size: 0 }); best = strip(row); \
          const top = [row].map((r) => strip(r)).reduce((m, x) => x.up > m.up ? x : m, { size: 0, up: 0 }); \
          s.size = box.best.up + out.length + best.up + top.up; s.text = JSON.stringify(strip(row));",
        ),
        (
            "",
            "const p: { x?: Row } = { x: row }; const c = { x: { size: 0 }, ...p }; s.text = c.x.note ?? \"\";",
        ),
        (
            "",
            "const plain = { size: i }; const filled = { note: \"none\", ...plain }; \
              const list: { size: number }[] = []; list.push({ ...row }); s.text = filled.note; s.size = list.length;",
        ),
    ] {
        let declarations = format!("{ROW} {declarations}");
        let body = format!("const row: Row = {{ size: 1, note: t }}; {body}");
        if let CompileResponse::Rejected(found) = parity(&source(&declarations, &body)) {
            refused.push(format!("{declarations} {body}: {found:?}"));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// A value from elsewhere can have a field that its type does not name, so it
/// does not stand for a type that names the field.
#[test]
fn a_record_that_can_have_a_hidden_field_is_refused_where_the_field_is_read() {
    let unknown = "does not name the field `note`. Declare the type of the value with `note?`, \
                   or write the record in place with its fields";
    let extra = "also has the field `note`, which the type expected here does not have. Declare \
                 that type with `note?`";
    let strip = "const strip = (r: { size: number }) => ({ ...r });";
    let mut wrong = vec![];
    for (declarations, body, reason) in [
        // The record of a parameter, a call, a list or an annotated constant.
        (
            strip,
            "s.text = [row].map((item) => note(strip(item))).join();",
            unknown,
        ),
        (
            strip,
            "s.text = JSON.stringify([row].map((item) => note(strip(item))));",
            unknown,
        ),
        (
            strip,
            "s.text = JSON.stringify({ all: note({ ...strip(row) }) });",
            unknown,
        ),
        (
            "const again = (r: { size: number }) => note({ ...r });",
            "s.text = again({ size: 1 });",
            unknown,
        ),
        (
            "const again = (r: { size: number }) => { const c = { ...r }; return note(c); };",
            "s.text = again({ size: 1 });",
            unknown,
        ),
        (
            "const again = (r: { size: number } | null) => r ? note(r) : \"-\";",
            "s.text = again(null);",
            unknown,
        ),
        (
            "const again = (box: { a: { size: number } }) => note(box.a);",
            "s.text = again({ a: { size: 1 } });",
            unknown,
        ),
        (
            "const save = (r: { size: number }) => JSON.stringify(r);",
            "s.text = save(row);",
            extra,
        ),
        (
            "",
            "const plain: { size: number } = { size: 1 }; s.text = note(plain);",
            unknown,
        ),
        (
            "",
            "const list = [{ size: 1 }]; s.text = notes(list);",
            unknown,
        ),
        (
            "",
            "const list = [{ size: 1 }]; s.text = list.map(note).join();",
            unknown,
        ),
        (
            "",
            "const box = { rows: [{ size: 1 }] }; const all = (box: { rows: readonly Row[] }) => notes(box.rows); s.text = all(box);",
            unknown,
        ),
        (
            "",
            "const list: { size: number }[] = []; list.push({ ...row }); s.text = list.map(note).join();",
            unknown,
        ),
        (
            "",
            "const list: { size: number }[] = [{ size: 2 }]; s.text = list.map(note).join(); list.push({ ...row });",
            unknown,
        ),
        (
            "",
            "let plain = { size: 1 }; plain = row; s.size = plain.size;",
            extra,
        ),
        // A choice whose narrower record comes from elsewhere.
        (
            "const pick = (first: boolean, a: { size: number }, b: Row) => first ? a : b;",
            "s.size = pick(i > 1, { size: 1 }, row).size;",
            unknown,
        ),
        (
            "const pick = (first: boolean, a: { size: number }, b: Row) => { if (first) return a; return b; };",
            "s.size = pick(i > 1, { size: 1 }, row).size;",
            unknown,
        ),
        (
            "const pick = (a: { size: number }, b?: Row) => note(b ?? a);",
            "s.text = pick({ size: 1 }, row);",
            unknown,
        ),
        (
            "type Dot = { kind: \"dot\"; note?: string }; type Shape = Dot | { kind: \"box\"; side: number }; \
          const read = (x: Shape) => x.kind === \"dot\" ? x.note ?? \"\" : \"\"; const pick = (a: { size: number }) => read({ kind: \"dot\", ...a });",
            "s.text = pick({ size: 1 });",
            unknown,
        ),
        (
            "const pick = (a: { size: number }, b: Row) => deep(a.size > 1 ? { a } : { a: b });",
            "s.text = pick({ size: 1 }, row);",
            unknown,
        ),
        // TypeScript reads such a choice with the fields that both types name.
        (
            "",
            "const plain = { size: 1 }; const list = [plain, row]; s.size = list.length;",
            unknown,
        ),
        (
            "",
            "const plain = { size: 1 }; const list = [row, plain]; s.size = list.length;",
            extra,
        ),
        (
            "",
            "const plain = { size: 1 }; const c = i > 1 ? plain : row; s.size = c.size;",
            unknown,
        ),
        (
            "",
            "const plain = { size: 1 }; const maybe: Row | undefined = i > 1 ? row : undefined; s.size = (maybe ?? plain).size;",
            unknown,
        ),
        (
            "",
            "const plain = { size: 1 }; const list = [{ a: plain }, { a: row }]; s.size = list.length;",
            unknown,
        ),
        (
            "",
            "const plain = { size: 1 }; const list = [plain, { size: 2, note: t }]; s.size = list.length;",
            extra,
        ),
    ] {
        let declarations = format!("{ROW} {declarations}");
        let body = format!("const row: Row = {{ size: 1, note: t }}; {body}");
        match parity(&source(&declarations, &body)) {
            CompileResponse::Rejected(found) => {
                if found[0].rule != "PLAN-61" || !found[0].message.contains(reason) {
                    wrong.push(format!("{body}: {found:?}"));
                }
            }
            _ => wrong.push(format!("compiled: {declarations} {body}")),
        }
    }
    // A stored row, and the spread of one.
    for read in [
        "note(strip(item))",
        "note({ ...strip(item) })",
        "note(item.size > 1 ? strip(item) : item)",
    ] {
        let response = parity(&request(&format!(
            r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ items: Default<{{ size: number; note?: string }}[], []>; text: Default<string, ""> }};
{ROW} {strip}
const load = handler<{{ t: string }}, State>((_, s) => {{ s.text = s.items.map((item) => {read}).join(); }});
export default pattern((s: PatternState<State>) => ({{ text: s.text, items: s.items, load: load(s) }}));"#
        )));
        match response {
            CompileResponse::Rejected(found) if found[0].message.contains(unknown) => {}
            CompileResponse::Rejected(found) => wrong.push(format!("{read}: {found:?}")),
            _ => wrong.push(format!("compiled: {read}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The comparator of a view reads the defaults of the fields of both rows.
#[test]
fn a_view_sorts_rows_by_a_field_with_a_default() {
    accepted(&request(
        r#"import { pattern, UI, type PatternState, type Default } from '@commonfabric/pattern-language';
type Item = { name: string; size?: number };
type State = { items: Default<Item[], []> };
export default pattern((s: PatternState<State>) => ({
  [UI]: <ul>{s.items.toSorted(({ size: a = 5 }, { size: b = 5 }) => a - b).map((item) => <li>{item.name}</li>)}</ul>,
}));"#,
    ));
}

/// A default runs in the calls that need it, so a change that it makes counts
/// as a change by the function.
#[test]
fn what_a_default_changes_or_calls_belongs_to_the_function() {
    let next = "function next(s: PatternState<State>): number { s.size += 1; return s.size; } \
                function tag(s: PatternState<State>, id = next(s)): string { return `#${id}`; }";
    let found = problem(next, "s.text = ns.reduce((all, n) => all + tag(s), \"\");");
    assert!(found.message.contains("read-only callback"), "{found:?}");
    let (compiled, _) = accepted(&source(
        next,
        "s.text = ns.map(() => `${tag(s)}${s.size}`).join();",
    ));
    assert!(!compiled.flows.is_empty());
    let found = parity(&request(
        r#"import { htmlToMarkdown, pattern, type PatternState, type Default } from '@commonfabric/pattern-language';
type State = { html: Default<string, ""> };
const text = (html: string, shown = htmlToMarkdown(html)) => shown;
export default pattern((s: PatternState<State>) => ({ text: text(s.html) }));"#,
    ));
    let CompileResponse::Rejected(found) = found else {
        panic!("compiled a view that needs the server");
    };
    assert!(found[0].message.contains("only on the server"), "{found:?}");
}

/// The default of an event's field runs in a handler that also has a state.
#[test]
fn a_field_of_an_event_has_a_default() {
    for event in ["{ size = 3 }", "{ size = 3, unit = `${size}` }"] {
        accepted(&request(&format!(
            r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ size: Default<number, 0>; nums: Default<number[], []> }};
const load = handler<{{ size?: number; unit?: string }}, State>(({event}, s) => {{
  for (let i = 0; i < size; i++) s.size += i;
}});
export default pattern((s: PatternState<State>) => ({{ size: s.size, nums: s.nums, load: load(s) }}));"#
        )));
    }
}

/// Whether the copy of a record exists depends on what decided that the record
/// does, also if the copy has no field of it.
#[test]
fn a_record_without_a_field_keeps_the_label_of_the_choice() {
    let options = "type Options = { wide?: boolean }; \
                   const mode = (options?: Options) => options ? \"on\" : \"off\";";
    let found = problem(
        options,
        "const chosen = s.secret > 0 ? {} : undefined; s.text = mode(chosen);",
    );
    assert_eq!(found.rule, "D18", "{found:?}");
    assert!(
        found.message.contains("secret") && found.message.contains("text"),
        "{found:?}"
    );
    accepted(&source(
        options,
        "const chosen = i > 0 ? {} : undefined; s.text = mode(chosen);",
    ));
}

#[test]
fn a_call_or_a_default_that_cannot_work_says_why() {
    let mut wrong = vec![];
    for (declarations, body, reason) in [
        (
            "const name = (t: string, size = 10) => `${t}${size}`;",
            "s.text = name();",
            "the function takes 1 to 2, not 0",
        ),
        (
            "const name = (t: string, size = 10) => `${t}${size}`;",
            "s.text = name(t, 1, 2);",
            "the function takes 1 to 2, not 3",
        ),
        (
            "",
            "s.nums = [i, undefined].toSorted((a = 0, b = 0) => a - b).map((x) => x ?? 0);",
            "A comparator cannot give a default",
        ),
        (
            "const name = (t: string, size = 10) => `${t}${size}`;",
            "s.text = name(t, t);",
            "String is not assignable to Number",
        ),
        (
            "const name = (t: string, size: number | undefined, unit?: string) => `${t}${size ?? 0}${unit ?? \"\"}`;",
            "s.text = name(t);",
            "no `?` and no default",
        ),
        (
            "const name = (t: string, size: number | undefined) => `${t}${size ?? 0}`; const alias = name;",
            "s.text = alias(t);",
            "no `?` and no default",
        ),
        (
            "const kind = (value = undefined) => value === undefined ? \"none\" : \"one\";",
            "s.text = kind();",
            "`value?: string`",
        ),
    ] {
        match parity(&source(declarations, body)) {
            CompileResponse::Rejected(found) if found[0].message.contains(reason) => {}
            CompileResponse::Rejected(found) => wrong.push(format!("{body}: {found:?}")),
            _ => wrong.push(format!("compiled: {declarations} {body}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    for (parameters, reason) in [
        (
            "(event = { t: \"\" }, s)",
            "A handler always gets its event and its state",
        ),
        (
            "({ t }, { size = 3 })",
            "Declare the default in the state type",
        ),
    ] {
        let response = parity(&request(&format!(
            r#"import {{ handler, pattern, type PatternState, type Default }} from '@commonfabric/pattern-language';
type State = {{ size: Default<number, 0> }};
const load = handler<{{ t: string }}, State>({parameters} => {{}});
export default pattern((s: PatternState<State>) => ({{ size: s.size, load: load(s) }}));"#
        )));
        let CompileResponse::Rejected(found) = response else {
            panic!("compiled: {parameters}");
        };
        assert!(found[0].message.contains(reason), "{parameters}: {found:?}");
    }
}
