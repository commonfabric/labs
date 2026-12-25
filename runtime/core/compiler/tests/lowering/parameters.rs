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
        (
            "type Row = { note?: string; size: number }; \
             const note = (row: Row) => row.note ?? \"\";",
            "const plain = { size: 2 }; const noted = { note: t, size: 1 }; \
             s.text = note(i > 1 ? { size: i } : { note: t, size: 1 }) + note(i > 1 ? plain : noted);",
        ),
        (
            "type Row = { size: number; note?: string }; \
             const note = (row: Row) => row.note ?? \"\"; \
             const pick = (row?: Row) => { const plain = { size: 1 }; return note(row ?? plain); }; \
             const or = (row?: Row) => { const plain = { size: 1 }; return row || plain; }; \
             const early = (row: Row, now: boolean) => { const plain = { size: 1 }; if (now) return row; return plain; };",
            "const row: Row = { size: 2, note: t }; const plain = { size: 3 }; const list = [plain, row]; \
             s.text = pick(row) + note(or(row)) + note(early(row, i > 1)) + list.map(note).join() + note(i > 1 ? row : plain);",
        ),
        (
            "type Row = { size: number; note?: string }; \
             const note = (row: Row) => row.note ?? \"\"; \
             const size = (row: { size: number }) => note(row); \
             const either = (row: { size: number } | null) => row ? note(row) : \"-\";",
            "const row = { size: 2, note: t, color: \"red\" }; s.text = size(row) + either(row) + either(null);",
        ),
        (
            "type Kind = \"a\" | \"b\"; \
             const name = (n: number, t = n > 2 ? \"big\" : \"small\") => t; \
             const only = (kind: Kind) => kind === \"a\" ? 1 : 2; \
             const both = (kind: Kind, other = kind) => only(kind) + only(other);",
            "s.text = name(i) + name(i, t); s.size = both(\"a\") + both(\"a\", \"b\");",
        ),
        (
            "type Row = { size: number; note?: string };",
            "s.text = [undefined, { size: 1, note: t }].map((row: Row = { size: 0 }) => row.note ?? \"\").join(); \
             s.nums = [i > 1 ? 1 : undefined].map((x = 9) => x);",
        ),
        (
            "type Row = { size: number; note?: string }; const note = (row: Row) => row.note ?? \"\";",
            "const plain = { size: 1 }; const list = [plain, { size: 2, note: t }]; \
             s.text = list.map(note).join();",
        ),
        // A spread can leave out a field that nothing reads later.
        (
            "type Row = { size: number; note?: string };",
            "const row: Row = { size: 1, note: t }; const list: { size: number }[] = []; \
             list.push({ ...row }); s.size = list.length;",
        ),
        // A guard leaves one case of a tagged union.
        (
            "type Round = { kind: \"round\"; r: number }; type Named = { kind: \"named\"; name: string }; \
             type Shape = Round | Named; \
             const pick = (x: Shape): Round | undefined => { if (x.kind === \"round\") return x; return undefined; }; \
             const choose = (x: Shape) => x.kind === \"round\" ? x : null;",
            "const shapes: Shape[] = [{ kind: \"round\", r: i }, { kind: \"named\", name: t }]; \
             const out: Round[] = []; \
             for (const x of shapes) { if (x.kind === \"round\") { \
               out.push(x); const list = [x]; const both = { x, n: 1 }; const y: Round = x; \
               s.size = list.length + both.n + both.x.r + y.r + (pick(x)?.r ?? 0) + (choose(x)?.r ?? 0); \
             } } \
             s.nums = out.map((x) => x.r).concat(choose({ kind: \"round\", r: 3 })?.r ?? 0);",
        ),
        (
            "type Box = { nums: number[]; note?: string }; \
             const grow = (box: Box): number => { box.nums.push(4); return box.nums.length; };",
            "const own = [1]; const box = { nums: own }; s.size = grow(box); s.nums = own;",
        ),
        (
            "",
            "const plain = { size: 1 }; const list = [plain, { size: 2, note: t }]; s.size = list.length;",
        ),
    ] {
        if let CompileResponse::Rejected(found) = parity(&source(declarations, body)) {
            panic!("{declarations} {body}: {found:?}");
        }
    }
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
            "type Row = { size: number; note?: string };",
            "const row: Row = { size: 1, note: t }; let plain = { size: 1 }; plain = row; s.size = plain.size;",
            "also has the field `note`",
        ),
        (
            "type Row = { size: number; note?: string }; const note = (row: Row) => row.note ?? \"\";",
            "const row: Row = { size: 1, note: t }; const list: { size: number }[] = []; \
             list.push({ ...row }); s.text = list.map(note).join();",
            "A spread makes a record of this type",
        ),
        (
            "type Row = { size: number; note?: string }; const note = (row: Row) => row.note ?? \"\";",
            "const row: Row = { size: 1, note: t }; const list: { size: number }[] = [{ size: 2 }]; \
             s.text = list.map(note).join(); list.push({ ...row }); s.size = list.length;",
            "also has the field `note`",
        ),
        (
            "const notes = (rows: readonly { size: number; note?: string }[]) => rows.map((row) => row.note ?? \"\").join();",
            "const list = [{ size: 1 }]; s.text = notes(list);",
            "made without the field `note`",
        ),
    ] {
        let found = problem(declarations, body);
        assert!(found.message.contains(reason), "{body}: {found:?}");
    }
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
