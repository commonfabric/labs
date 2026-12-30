//! Notices for the handlers of a drawn pattern that cannot run.

use super::*;

const PAGE: &str = r#"
import { type Default, handler, type InstanceRef, pattern, type PatternState, type PerSession, type PerUser, UI, type Verb } from "@commonfabric/pattern-language";
interface Line { text: string }
interface State {
  total: Default<number, 0>;
  tab: PerSession<Default<number, 0>>;
  lines: Default<Line[], []>;
  other: InstanceRef<{ add: Verb<void> }>;
}
interface Own { STATE }
const up = handler<void, State>((_, s) => { s.total += 1; });
const press = handler<void, Own>((_, k) => { DOES });
const Part = pattern((k: PatternState<Own>) => ({
  [UI]: <p><button onClick={press(k)}>Press</button></p>,
}));
export default pattern((s: PatternState<State>) => ({ [UI]: <main>USE</main> }));"#;

/// A page that draws a part. The case gives the part's state, what the handler
/// does, and the element.
fn page(case: &str) -> String {
    let [state, does, element] = *case.split(" | ").collect::<Vec<_>>() else {
        panic!("{case}")
    };
    PAGE.replace(
        "STATE",
        &format!("t: PerSession<Default<number, 0>>; {state}"),
    )
    .replace("DOES", does)
    .replace("USE", element)
}

/// The messages for a page.
fn notices(page: &str) -> Vec<String> {
    let response = compile_in_process(&request(page));
    let CompileResponse::Analyzed { diagnostics, .. } = response else {
        panic!("{page}: {response:?}")
    };
    diagnostics
        .into_iter()
        .filter(|d| d.rule == "DATA-36")
        .inspect(|d| assert_eq!(d.severity, Severity::Notice))
        .map(|d| d.message)
        .collect()
}

/// The handler uses a stored field, which a drawn pattern does not have yet.
#[test]
fn a_part_whose_handler_cannot_run_has_a_notice() {
    for case in [
        "n: Default<number, 0> | k.n += 1; | <Part />",
        "n: Default<number, 0> | k.t = k.n; | <Part />",
        "n: PerUser<Default<number, 0>> | k.n += 1; | <Part />",
        "n: number | k.n += 1; | <Part n={s.total} />",
        "n: number | k.t = k.n; | <Part n={s.total} />",
        "n: PerSession<number> | k.n += 1; | <Part n={s.tab} />",
        "n: Verb<void> | k.n(); | <Part n={up(s)} />",
        "n: Line[] | k.t = k.n.length; | <Part n={s.lines} />",
        r#"n: Line[] | k.n.push({ text: "a" }); | <Part n={s.lines} />"#,
        r#"n: Line[] | for (const l of k.n) l.text = "a"; | <Part n={s.lines} />"#,
        "n: Default<Line[], []> | k.t = k.n.length; | <Part />",
        r#"n: Default<Line[], []> | k.n.push({ text: "a" }); | <Part />"#,
        "n: PerUser<Default<Line[], []>> | k.t = k.n.length; | <Part />",
    ] {
        let found = notices(&page(case));
        let [message] = &found[..] else {
            panic!("{case}: {found:?}")
        };
        assert!(
            message.contains("a handler that uses `n` yet"),
            "{case}: {message}"
        );
    }
    let both = "a: Default<number, 0>; b: number | k.a = k.b; | <Part b={s.total} />";
    assert!(notices(&page(both))[0].contains("that uses `a`, `b` yet"));
}

/// A server that draws the parts of a page leaves out the whole pattern here.
#[test]
fn a_handler_that_no_control_uses_has_a_notice() {
    let page = page("n: number | k.n += 1; | <Part n={s.total} />");
    let unused = page.replace(
        "<button onClick={press(k)}>Press</button></p>",
        "{k.n}</p>, press: press(k)",
    );
    assert_ne!(page, unused);
    assert_eq!(notices(&unused).len(), 1);
}

/// The handler runs, does not use the field that it declares, or calls another
/// instance. A pattern that the page does not draw has no notice either.
#[test]
fn other_handlers_have_no_notice() {
    for case in [
        "n: PerSession<Default<number, 0>> | k.n += 1; | <Part />",
        "n: Default<number, 0> | k.n += 1; | {s.total}",
        "n: Default<number, 0> | k.t = 1; | <Part />",
        "n: number | k.t = 1; | <Part n={s.total} />",
        "n: Default<Line[], []> | k.t = 1; | <Part />",
        "n: Line[] | k.t = 1; | <Part n={s.lines} />",
        "n: Verb<void> | k.t = 1; | <Part n={up(s)} />",
        "n: InstanceRef<{ add: Verb<void> }> | k.n.add(); | <Part n={s.other} />",
    ] {
        assert_eq!(notices(&page(case)), [""; 0], "{case}");
    }
    // The page passes its own handler, and the part gives that to its control.
    let page = page("n: number; go: Verb<void> |  | <Part n={s.total} go={up(s)} />");
    let own = page
        .replace("handler<void, Own>((_, k) =>", "handler<void, {}>(() =>")
        .replace("press(k)", "k.go");
    assert_eq!(notices(&own), [""; 0]);
}

#[test]
fn a_stored_field_passed_to_a_handler_needs_no_notice() {
    let source = page("n: number | k.n += 1; | <Part n={s.total} />")
        .replace("t: PerSession<Default<number, 0>>;", "");
    assert!(notices(&source).is_empty());
}
