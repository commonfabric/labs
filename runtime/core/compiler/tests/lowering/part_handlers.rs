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

/// A page that uses a part with `state`, whose handler `does` something.
fn page([state, does, using]: [&str; 3]) -> String {
    PAGE.replace("STATE", state)
        .replace("DOES", does)
        .replace("USE", using)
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

/// The handler would need a stored field, which a drawn pattern does not have yet.
#[test]
fn a_part_whose_handler_cannot_run_has_a_notice() {
    const TAB: &str = "t: PerSession<Default<number, 0>>; n: number";
    const VERB: &str = "t: PerSession<Default<number, 0>>; n: Verb<void>";
    for (part, named) in [
        (["n: Default<number, 0>", "k.n += 1;", "<Part />"], "`n`"),
        (
            ["n: PerUser<Default<number, 0>>", "k.n += 1;", "<Part />"],
            "`n`",
        ),
        (["n: number", "k.n += 1;", "<Part n={s.total} />"], "`n`"),
        (
            ["n: PerSession<number>", "k.n += 1;", "<Part n={s.tab} />"],
            "`n`",
        ),
        (
            [
                "n: Line[]",
                r#"k.n.push({ text: "a" });"#,
                "<Part n={s.lines} />",
            ],
            "`n`",
        ),
        ([TAB, "k.t = k.n;", "<Part n={s.total} />"], "`n`"),
        ([VERB, "k.t = 1;", "<Part n={up(s)} />"], "`n`"),
        (
            [
                "a: Default<number, 0>; b: number",
                "k.a = k.b;",
                "<Part b={s.total} />",
            ],
            "`a`, `b`",
        ),
    ] {
        let found = notices(&page(part));
        let [message] = &found[..] else {
            panic!("{part:?}: {found:?}")
        };
        let named = format!("a handler that has {named} in its state");
        assert!(message.contains(&named), "{part:?}: {message}");
    }
}

/// A server that draws the parts of a page leaves out the whole pattern here.
#[test]
fn a_handler_that_no_control_uses_has_a_notice() {
    let page = page(["n: number", "k.n += 1;", "<Part n={s.total} />"]);
    let unused = page.replace(
        "<button onClick={press(k)}>Press</button></p>",
        "{k.n}</p>, press: press(k)",
    );
    assert_ne!(page, unused);
    assert_eq!(notices(&unused).len(), 1);
}

/// The first handler runs. The others are not drawn, or call another instance.
#[test]
fn other_handlers_have_no_notice() {
    for part in [
        ["n: PerSession<Default<number, 0>>", "k.n += 1;", "<Part />"],
        [
            "n: PerSession<Default<number, 0>>",
            "k.n += 1;",
            "{s.total}",
        ],
        ["n: Default<number, 0>", "k.n += 1;", "{s.total}"],
        [
            "n: InstanceRef<{ add: Verb<void> }>",
            "k.n.add();",
            "<Part n={s.other} />",
        ],
    ] {
        assert_eq!(notices(&page(part)), [""; 0], "{part:?}");
    }
    // The page passes its own handler, and the part gives that to its control.
    let page = page([
        "n: number; go: Verb<void>",
        "",
        "<Part n={s.total} go={up(s)} />",
    ]);
    let own = page
        .replace("handler<void, Own>((_, k) =>", "handler<void, {}>(() =>")
        .replace("press(k)", "k.go");
    assert_eq!(notices(&own), [""; 0]);
}
