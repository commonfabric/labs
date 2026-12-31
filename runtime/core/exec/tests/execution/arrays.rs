//! Changes of local arrays in place: what every name of an array sees, and
//! what a change costs.

use super::{json::App, *};

fn app(body: &str) -> App {
    App::new(&format!(
        r#"import {{ handler, pattern, type Default, type PatternState }} from '@commonfabric/pattern-language';
        type State = {{ written: Default<string, ""> }};
        function drop(list: number[]) {{ list.pop(); list[0] = 5; }}
        const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{ {body} }});
        export default pattern((s: PatternState<State>) => ({{ written: s.written, load: load(s) }}));"#
    ))
}

/// Both executors run each body, and must agree on its result, its labels and
/// its use of fuel. The expected texts are those of JavaScript.
#[test]
fn a_change_of_an_array_shows_through_every_name_of_it() {
    for (body, expected) in [
        ("const b = a; b.push(4); b[4] = 5; b[0] = 9;", "[9,1,2,4,5]"),
        ("const b = a; b.pop(); b.shift();", "[1]"),
        (
            "const b = a.sort((x, y) => x - y); b.push(b.unshift(0, 7));",
            "[0,7,1,2,3,5]",
        ),
        ("const r = { l: a }; r.l.reverse(); r.l.pop();", "[2,1]"),
        ("const g = [a, a]; for (const l of g) l.shift();", "[2]"),
        (
            "const b = text === \"\" ? [0] : a; b.fill(6, 1);",
            "[3,6,6]",
        ),
        (
            "if (text !== \"\") { const b = a; b.splice(1, 1, 8, 8); }",
            "[3,8,8,2]",
        ),
        ("drop(a);", "[5,1]"),
        (
            "const b = [...a]; b.pop(); b[0] = 7; const c = a.slice(); c.sort(); c.shift();",
            "[3,1,2]",
        ),
        ("for (const x of a) { if (x === 3) a.pop(); }", "[3,1]"),
        (
            "for (const i of a.keys()) { if (i < 2) a.push(i); }",
            "[3,1,2,0,1]",
        ),
        (
            "a.forEach((x) => { if (x === 3) a.splice(0, 0, 9); });",
            "[9,9,9,3,1,2]",
        ),
        (
            "const b = a; switch (a.length) { case 2: a.shift(); break; case 3: case 4: b.pop(); a.push(4); break; default: a.shift(); }",
            "[3,1,4]",
        ),
        (
            "for (const x of a) { switch (x) { case 3: a.pop(); continue; case 1: a[0] = 8; } a.push(5); if (a.length > 3) break; }",
            "[8,1,5,5]",
        ),
        (
            "const kept = a.map((x) => x); a.shift(); a.push(kept.length);",
            "[1,2,3]",
        ),
        ("while (a.length > 0) a.shift(); a.pop(); a[0] = 4;", "[4]"),
        (
            "const m = new Map<string, number[]>([[\"x\", a]]); m.set(\"y\", a); a.push(4); const b = m.get(\"y\"); if (b) b.push(5);",
            "[3,1,2,4,5]",
        ),
        (
            "const m = new Map<string, number[]>([[\"x\", [...a]]]); a.push(4); const b = m.get(\"x\"); if (b) a.push(b.length);",
            "[3,1,2,4,3]",
        ),
        (
            "const m = new Map<string, number[]>([[\"x\", a]]); const g = [...m.values()]; m.set(\"x\", [0]); for (const l of g) l.push(6);",
            "[3,1,2,6]",
        ),
        (
            "const g = [[0], [0]]; g.fill(a, 1); g.splice(0, 1, a, a); for (const l of g) l.push(l.length);",
            "[3,1,2,3,4,5]",
        ),
        (
            "const p: { w?: number }[] = [{}, { w: 44 }]; for (const x of p) { const q = { w: \"x\", ...x }; a.push(JSON.stringify(q).length); }",
            "[3,1,2,9,8]",
        ),
        (
            "for (const [i, x] of a.entries()) if (i < 2) a[i + 1] = (a[i + 1] ?? 0) + x;",
            "[3,4,6]",
        ),
        (
            "for (const x of a.values()) { a[2] = 9; a[0] = x; }",
            "[9,1,9]",
        ),
        (
            "for (const i of a.keys()) { if (i === 0) a.pop(); a[0] = i; }",
            "[1,1]",
        ),
        (
            "a.forEach((x) => { if (x > 1) a.push(x); });",
            "[3,1,2,3,2]",
        ),
        (
            "const r: { n?: number; k: number } = { k: 1 }; const w = { ...r, n: 4 }; a.push(w.n);",
            "[3,1,2,4]",
        ),
        (
            "const r: { n?: number } = {}; const w = { ...r, ...{ n: 5 } }; a.push(w.n);",
            "[3,1,2,5]",
        ),
        (
            "const w = { ...{ n: 6, k: 7 }, k: \"x\" }; a.push(w.n, w.k.length);",
            "[3,1,2,6,1]",
        ),
        ("(a.length > 2 ? a : [0]).push(8);", "[3,1,2,8]"),
    ] {
        let body = format!("const a = [3, 1, 2]; {body} s.written = JSON.stringify(a);");
        let mut app = app(&body);
        let run = app.load_as_reference("x", 100_000);
        assert_eq!(app.written(&run, "written"), json::text(expected), "{body}");
    }
}

/// The verifier checks the same order of parameters. The compiler gives no plan
/// with captures here, so the test adds one.
#[test]
fn the_comparison_of_a_sort_gets_two_elements_and_then_its_captures() {
    let mut app =
        app("const a = [-3, 1, 2]; a.sort((x, y) => x - y); s.written = JSON.stringify(a);");
    app.change_plan(|plan| {
        let sort = plan
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.body.instructions)
            .scan(None, |first, instruction| {
                if let Operation::ArrayNew { elements } = &instruction.operation {
                    *first = elements.first().copied();
                }
                Some((*first, &mut instruction.operation))
            })
            .find_map(|(first, operation)| match operation {
                Operation::ArraySort {
                    compare, captures, ..
                } => {
                    captures.push(first?);
                    Some(*compare)
                }
                _ => None,
            });
        let compare = sort.expect("a sort after its array");
        let number = plan.functions[compare.0 as usize].body.parameters[0];
        let signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![number; 3],
            result: number,
        });
        let arithmetic = |op, left, right| Instruction {
            operation: Operation::NumberArithmetic {
                op,
                left: ValueId(left),
                right: ValueId(right),
            },
            result: Some(number),
        };
        let compare = &mut plan.functions[compare.0 as usize];
        compare.signature = signature;
        compare.result_label = LabelExpr::Dynamic;
        compare.body.parameters = vec![number; 3];
        // The captured `-3` turns the order around.
        compare.body.instructions = vec![
            arithmetic(Arithmetic::Subtract, 0, 1),
            arithmetic(Arithmetic::Multiply, 3, 2),
        ];
        compare.body.exit = Exit::Return {
            value: Some(ValueId(4)),
        };
    });
    let run = app.load_as_reference("x", 100_000);
    assert_eq!(app.written(&run, "written"), json::text("[2,1,-3]"));
}

#[test]
fn a_position_outside_an_array_ends_the_event_when_it_is_assigned() {
    for position in ["4", "-1", "0.5"] {
        let body =
            format!("const a = [3, 1, 2]; a[text.length + {position} - 1] = 4; s.written = \"x\";");
        let run = app(&body).load("x");
        assert!(run.result.is_err(), "{position}: {:?}", run.result);
    }
}

/// A queue and a stack take each element out once. An array that was copied for
/// each step would cost the square of the length.
#[test]
fn a_queue_and_a_stack_cost_about_the_same_for_each_element() {
    for (take, growth) in [("pop", 4.5), ("shift", 8.)] {
        let body = format!(
            "const rest: number[] = [];
             const length = text.length;
             for (let i = 0; i < length; i++) rest.push(i);
             let sum = 0;
             while (rest.length > 0) {{ sum += rest.{take}() ?? 0; }}
             s.written = JSON.stringify(sum);"
        );
        let mut app = app(&body);
        let mut fuel = |length: usize| {
            let run = app.load_as_reference(&"x".repeat(length), 1_000_000);
            let sum = (length * (length - 1) / 2).to_string();
            assert_eq!(app.written(&run, "written"), json::text(&sum));
            run.fuel_used as f64
        };
        let (short, long) = (fuel(1000), fuel(4000));
        assert!(long < growth * short, "{take}: {short} {long}");
    }
}

/// An assignment to the state stores what the array holds at that moment.
#[test]
fn an_array_can_change_after_it_was_stored() {
    let mut app = App::new(
        r#"
import { handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
type State = { written: Default<string, "">; kept: number[]; boxed: { list: number[] } };
const load = handler<{ text: string }, State>((_, s) => {
  const a = [3, 1, 2];
  s.kept = a;
  a.push(4);
  a[0] = 5;
  s.kept = [...a, ...s.kept];
  s.boxed = { list: a };
  a.pop();
  s.written = `${JSON.stringify(s.kept)} ${JSON.stringify(s.boxed)} ${JSON.stringify(a)}`;
});
export default pattern((s: PatternState<State>) => ({
  written: s.written, kept: s.kept, boxed: s.boxed, load: load(s),
}));
"#,
    );
    let (kept, boxed) = (app.field("kept"), app.field("boxed"));
    let row = app.world.rows.get_mut(&app.row).unwrap();
    let public = app.labels.public();
    let empty = Datum::new(Value::Array(vec![]), public.clone());
    row.fields.insert(kept, empty.clone());
    let record = Value::Record([(0, empty)].into());
    row.fields.insert(boxed, Datum::new(record, public));
    let run = app.load_as_reference("", 1_000_000);
    let expected = "[5,1,2,4,3,1,2] {\"list\":[5,1,2,4]} [5,1,2]";
    assert_eq!(app.written(&run, "written"), json::text(expected));
}

/// The limit is the one of an array. The refusal names it.
#[test]
fn a_group_with_too_many_entries_ends_the_event_and_stores_nothing() {
    let mut app = app("s.written = \"started\";
        const m = new Map<string, number[]>();
        const length = text.length;
        for (let i = 0; i < length; i++) {
          const g = m.get(\"a\") ?? [];
          g.push(i);
          m.set(\"a\", g);
        }
        s.written = \"done\";");
    let run = app.load_as_reference(&"x".repeat(4_096), 1_000_000);
    assert_eq!(app.written(&run, "written"), json::text("done"));
    let run = app.load_as_reference(&"x".repeat(4_097), 1_000_000);
    assert_eq!(run.result.unwrap_err().fault, RunFault::ResourceLimit);
    let elements = commonfabric_core_exec::runtime::Limit::Elements;
    assert_eq!(run.bound, Some((elements, 4_096)));
    assert!(run.changes.is_empty());
}

/// A `Map`, a record and an array hold a list by reference, so a change of the
/// list after it was stored copies nothing.
#[test]
fn grouping_costs_about_the_same_for_each_entry() {
    let list = "const m = new Map<string, number[]>();";
    let record = "const m = new Map<string, { n: number; list: number[] }>();";
    for (groups, before, step, values, count) in [
        (
            1,
            list,
            "const g = m.get(k) ?? []; g.push(i); m.set(k, g);",
            "m.values()",
            "g.length",
        ),
        (
            7,
            list,
            "const g = m.get(k) ?? []; g.push(i); m.set(k, g);",
            "m.values()",
            "g.length",
        ),
        (
            1,
            list,
            "let g = m.get(k); if (g === undefined) { g = []; m.set(k, g); } g.push(i);",
            "m.values()",
            "g.length",
        ),
        (
            7,
            record,
            "const g = m.get(k) ?? { n: 0, list: [] }; g.list.push(i); m.set(k, { ...g, n: g.n + 1 });",
            "m.values()",
            "(g.n === g.list.length ? g.n : 0)",
        ),
        (
            1,
            "const all: number[][] = [[]];",
            "const g = all[0] ?? []; g.push(k.length > 0 ? i : 0); all[0] = g;",
            "all",
            "g.length",
        ),
    ] {
        let mut app = app(&format!(
            "{before}
             const length = text.length;
             for (let i = 0; i < length; i++) {{ const k = JSON.stringify(i % {groups}); {step} }}
             let sum = 0;
             for (const g of {values}) sum += {count};
             s.written = JSON.stringify(sum);"
        ));
        let mut fuel = |length: usize| {
            let run = app.load_as_reference(&"x".repeat(length), 1_000_000);
            assert_eq!(
                app.written(&run, "written"),
                json::text(&length.to_string())
            );
            run.fuel_used as f64
        };
        let (short, long) = (fuel(400), fuel(4000));
        assert!(long < 10.5 * short, "{step}: {short} {long}");
    }
}
