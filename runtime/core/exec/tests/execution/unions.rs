//! Gives a value of one type to a field, a variable or a result whose type is a
//! union that can be absent.

use super::json::App;
use super::*;

#[test]
fn a_union_that_can_be_absent_takes_a_value_of_each_of_its_types() {
    for (value, [yes, no]) in [
        ("1.5", ["1.5", "1.5"]),
        ("'few'", ["few", "few"]),
        ("text", ["yes", "no"]),
        ("text.length", ["3", "2"]),
        ("color(text)", ["green", "yellow"]),
        ("spare(text)", ["green", "absent"]),
        ("maybe(text)", ["2", "absent"]),
        ("maybe(text) && 3", ["3", "absent"]),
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
