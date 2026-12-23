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
            "const kept = a.map((x) => x); a.shift(); a.push(kept.length);",
            "[1,2,3]",
        ),
        ("while (a.length > 0) a.shift(); a.pop(); a[0] = 4;", "[4]"),
    ] {
        let body = format!("const a = [3, 1, 2]; {body} s.written = JSON.stringify(a);");
        let mut app = app(&body);
        let run = app.load_as_reference("x", 100_000);
        assert_eq!(app.written(&run, "written"), json::text(expected), "{body}");
    }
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
             for (let i = 0; i < text.length; i++) rest.push(i);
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
