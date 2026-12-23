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
