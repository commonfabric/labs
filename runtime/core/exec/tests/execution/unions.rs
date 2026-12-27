//! Writes numbers and text to an optional field that can hold either.

use super::json::App;
use super::*;

/// Runs a handler that writes `value` to `out`. `chosen` is true for the text
/// "a". Returns what the field holds after "a" and after "b", without the case
/// that tags it.
#[track_caller]
fn written(value: &str) -> [Option<Value>; 2] {
    let mut app = App::new(&format!(
        r#"
        import {{handler, pattern, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out?: number | string }};
        const count = (chosen: boolean): number | undefined => chosen ? 2 : undefined;
        const color = (chosen: boolean): "red" | "blue" => chosen ? "red" : "blue";
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            const chosen = text === "a";
            s.out = {value};
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
        "#
    ));
    ["a", "b"].map(|text| {
        let run = app.load(text);
        assert!(run.result.is_ok(), "{value} {text}: {:?}", run.result);
        match app.written(&run, "out") {
            Value::Undefined => None,
            Value::Some(present) => match &*present.value {
                Value::Union { payload, .. } => Some((*payload.value).clone()),
                other => panic!("{value} {text}: {other:?}"),
            },
            other => panic!("{value} {text}: {other:?}"),
        }
    })
}

#[test]
fn an_optional_field_takes_each_case_of_its_union() {
    let number = |value| Some(Value::Number(Number::new(value)));
    let text = |value: &str| Some(Value::Text(value.into()));
    for (value, expected) in [
        ("1.5", [number(1.5), number(1.5)]),
        ("chosen ? 1.5 : 'few'", [number(1.5), text("few")]),
        ("chosen ? 1.5 : undefined", [number(1.5), None]),
        ("count(chosen)", [number(2.0), None]),
        ("chosen ? 'few' : count(chosen)", [text("few"), None]),
        ("color(chosen)", [text("red"), text("blue")]),
        ("chosen ? 1.5 : color(chosen)", [number(1.5), text("blue")]),
    ] {
        assert_eq!(written(value), expected, "{value}");
    }
}

#[test]
fn a_field_a_variable_and_a_result_take_the_same_value() {
    for (value, [yes, no]) in [
        ("1.5", ["1.5", "1.5"]),
        ("'few'", ["few", "few"]),
        ("text", ["yes", "no"]),
        ("text.length", ["3", "2"]),
        ("color(text)", ["green", "yellow"]),
        ("spare(text)", ["green", "absent"]),
        ("maybe(text)", ["2", "absent"]),
        ("maybe(text) && 3", ["3", "absent"]),
        ("known(text)", ["green", "7"]),
        ("either(text)", ["1.5", "few"]),
        ("maybe(text) ?? either(text)", ["2", "few"]),
        ("text === 'yes' ? 1.5 : 'few'", ["1.5", "few"]),
        ("text === 'yes' ? 1.5 : 2", ["1.5", "2"]),
        ("text === 'yes' ? 1.5 : undefined", ["1.5", "absent"]),
        ("text === 'yes' ? undefined : 'few'", ["absent", "few"]),
        (
            "text === 'yes' ? maybe(text) : color(text)",
            ["2", "yellow"],
        ),
        ("held({ value: maybe(text) })", ["2", "absent"]),
        ("held({ value: text })", ["yes", "no"]),
        ("[maybe(text), 'x'].at(0)", ["2", "absent"]),
    ] {
        let mut app = App::new(&format!(
            "import {{ handler, pattern, type Default, type PatternState }} from '@commonfabric/pattern-language';
            type Color = 'green' | 'yellow';
            type State = {{ field?: number | string; out: Default<string, ''> }};
            function color(text: string): Color {{ if (text === 'yes') return 'green'; return 'yellow'; }}
            function spare(text: string): Color | undefined {{ if (text === 'yes') return 'green'; return undefined; }}
            function known(text: string): number | string {{ const value = spare(text); return value !== undefined ? value : 7; }}
            function maybe(text: string): number | undefined {{ if (text === 'yes') return 2; return undefined; }}
            function either(text: string): number | string | undefined {{ if (text === 'yes') return 1.5; return 'few'; }}
            function held(given: {{ value?: number | string }}): number | string | undefined {{ return given.value; }}
            function show(value: number | string | undefined): string {{ return value === undefined ? 'absent' : `${{value}}`; }}
            function local(text: string): string {{ let value: number | string | undefined = undefined; value = {value}; return show(value); }}
            function result(text: string): number | string | undefined {{ return {value}; }}
            const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{
                s.field = {value};
                s.out = show(s.field) + ' ' + local(text) + ' ' + show(result(text));
            }});
            export default pattern((s: PatternState<State>) => ({{ out: s.out, load: load(s) }}));"
        ));
        for (text, shown) in [("yes", yes), ("no", no)] {
            let run = app.load(text);
            assert!(run.result.is_ok(), "{value} {text}: {:?}", run.result);
            let expected = Value::Text(format!("{shown} {shown} {shown}").as_str().into());
            assert_eq!(app.written(&run, "out"), expected, "{value} {text}");
        }
    }
}
