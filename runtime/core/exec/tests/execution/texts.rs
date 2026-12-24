//! What a loop over a text computes, and what it costs.

use super::{json::App, *};
use commonfabric_core_exec::runtime::HANDLER_BASE_FUEL;

fn app(body: &str) -> App {
    App::new(&format!(
        r#"import {{ handler, pattern, type Default, type PatternState }} from '@commonfabric/pattern-language';
        type State = {{ written: Default<string, ""> }};
        const load = handler<{{ text: string }}, State>(({{ text }}, s) => {{ {body} }});
        export default pattern((s: PatternState<State>) => ({{ written: s.written, load: load(s) }}));"#
    ))
}

/// A loop, and what it adds up to in a text of `n` copies of `añ\u{1f600}\n`.
type Loop = (&'static str, fn(usize) -> usize);

const LOOPS: [Loop; 11] = [
    (
        r#"for (let i = 0; i < text.length; i++) if (text[i] === "\n") sum += i;"#,
        ends,
    ),
    (
        r#"for (let i = text.length; i > 0; i--) if (text.at(-i) === "a") sum += text.length - i;"#,
        starts,
    ),
    (
        "for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 0xde00) sum += 1;",
        |n| n,
    ),
    (
        r#"for (let i = 0; i < text.length; i++) if (text.charAt(i) === "\n") sum += i;"#,
        ends,
    ),
    (
        r#"for (let i = 0; i < text.length; i++) if (text.substring(i + 2, i) === "añ") sum += i;"#,
        starts,
    ),
    (
        "for (let i = 0; i < text.length; i++) if (text.codePointAt(i) === 0x1f600) sum += 1;",
        |n| n,
    ),
    (
        r#"for (let i = 0; i < text.length; i++) if (text.slice(i, i + 2) === "añ") sum += i;"#,
        starts,
    ),
    (
        r#"for (let i = 0; i < text.length; i++) if (text.startsWith("ñ", i) && text.endsWith("a", i)) sum += i - 1;"#,
        starts,
    ),
    (
        r#"let at = text.indexOf("\n"); while (at >= 0) { sum += at; at = text.indexOf("\n", at + 1); }"#,
        ends,
    ),
    (
        r#"let at = text.length; while (at > 0) { at = text.lastIndexOf("a", at - 1); sum += at; }"#,
        starts,
    ),
    (
        r#"let at = 0; while (text.includes("a", at)) { at += 5; sum += 1; }"#,
        |n| n,
    ),
];

fn starts(n: usize) -> usize {
    5 * n * (n - 1) / 2
}

fn ends(n: usize) -> usize {
    starts(n) + 4 * n
}

/// Both executors run each loop, and must agree on its result, its labels and
/// its use of fuel. A text of ten times the length costs ten times as much.
#[test]
fn a_loop_over_a_text_costs_its_length() {
    for (body, sum) in LOOPS {
        let mut app = app(&format!(
            "let sum = 0; {body} s.written = JSON.stringify(sum);"
        ));
        let mut fuel = |n: usize| {
            let run = app.load_as_reference(&"añ\u{1f600}\n".repeat(n), 10_000_000);
            assert_eq!(
                app.written(&run, "written"),
                json::text(&sum(n).to_string()),
                "{body}"
            );
            run.fuel_used as f64
        };
        let (short, long) = (fuel(200), fuel(2_000));
        assert!(long < 10.5 * short, "{body}: {short} {long}");
    }
}

/// Both executors search the text. They must agree on the parts of each match
/// and on their labels. A named group can have the name of the searched text.
#[test]
fn a_handler_searches_a_long_text() {
    let mut app = app(r#"let sum = 0;
        for (const m of text.matchAll(/^> (?<input>\w+)/gm)) {
          sum += m.input.length + (m.groups?.input ?? "").length;
        }
        const last = text.match(/(?<none>x)?(?<input>[^\n]+)$/);
        const same = last?.input === text ? "same" : "other";
        s.written = `${JSON.stringify(sum)} ${same} ${last?.groups?.input ?? ""} ${last?.groups?.none ?? "none"}`;"#);
    let mail = "> quoted line\nA line of the answer.\n".repeat(1_000) + "The end";
    let run = app.load_as_reference(&mail, 10_000_000);
    let sum = 1_000 * (mail.len() + "quoted".len());
    let expected = format!("{sum} same The end none");
    assert_eq!(app.written(&run, "written"), json::text(&expected));
}

/// The fuel of one event is enough to search 150,000 characters of a mail.
#[test]
fn an_event_searches_a_hundred_and_fifty_thousand_characters() {
    let mail = format!(
        "{}On 12 May 2026, Ada <ada@example.org> wrote:\r\n",
        "A line of a mail that somebody wrote on some day.\r\n".repeat(30)
    );
    let mail = mail.repeat(150_000 / mail.len());
    for search in [r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g", "^On (.*) wrote:$/gm"] {
        let mut app = app(&format!(
            "let found = 0;
             for (const m of text.matchAll(/{search})) if (m[0] !== \"\") found += 1;
             s.written = JSON.stringify(found);"
        ));
        let run = app.load_as_reference(&mail, HANDLER_BASE_FUEL);
        let found = mail.matches("Ada").count().to_string();
        assert_eq!(app.written(&run, "written"), json::text(&found), "{search}");
    }
}

/// A text can have 1,048,576 code units. Both executors refuse a longer one, and
/// copy nothing for it.
#[test]
fn a_text_that_grows_beyond_the_limit_ends_the_event() {
    for (doublings, grow, fits) in [
        (20, "t += t;", true),
        (21, "t += t;", false),
        (19, "t = `${t}${t}`;", true),
        (10, "t = `${t}${t}${t}${t}`;", true),
        (11, "t = `${t}${t}${t}${t}`;", false),
    ] {
        let mut app = app(&format!(
            "let t = \"x\"; for (let i = 0; i < {doublings}; i++) {{ {grow} }}
             s.written = JSON.stringify(t.length);"
        ));
        let run = app.load_as_reference("", 1_000_000);
        let fault = run.result.err().map(|refused| refused.fault);
        let expected = (!fits).then_some(RunFault::Range);
        assert_eq!(fault, expected, "{grow} {doublings}");
    }
}

#[test]
fn a_handler_reads_every_character_of_ten_thousand() {
    let mut app = app(r#"let spaces = 0;
        for (let i = 0; i < text.length; i++) if (text[i] === " ") spaces++;
        s.written = JSON.stringify(spaces);"#);
    let run = app.load(&"word é ".repeat(1_430));
    assert_eq!(app.written(&run, "written"), json::text("2860"));
}
