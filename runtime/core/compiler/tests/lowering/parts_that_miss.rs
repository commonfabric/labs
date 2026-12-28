//! Notices for a page that cannot draw all of its patterns.

use super::*;

const PAGE: &str = r#"
import { type Default, generateText, handler, members, myRole, pattern, type PatternState, type PerSession, type TrustedActionWrite, UI, type Verb } from "@commonfabric/pattern-language";
interface Line { text: string }
interface State { lines: Default<Line[], []>; count: Default<number, 0>; tab: PerSession<Default<number, 0>>; show: Default<boolean, false>; to: string }
const more = handler<void, State>((_, s) => { s.count += 1; });
const flip = handler<void, { open: PerSession<Default<number, 0>> }>((_, k) => { k.open += 1; });
const Toggle = pattern((k: PatternState<{ open: PerSession<Default<number, 0>> }>) => ({ [UI]: <button onClick={flip(k)}>{k.open}</button> }));
const Shown = pattern((k: PatternState<{ open: PerSession<Default<number, 0>> }>) => ({ [UI]: <b>{k.open}</b> }));
const Unused = pattern((_: PatternState<{ open: PerSession<Default<number, 0>> }>) => ({ [UI]: <b>unused</b> }));
const Lines = pattern((k: PatternState<{ lines: Line[] }>) => ({ [UI]: <b>{k.lines.length}</b> }));
const Both = pattern((k: PatternState<{ open: PerSession<Default<number, 0>>; lines: Line[] }>) => ({ [UI]: <b>{k.open}{k.lines.length}</b> }));
const Go = pattern((k: PatternState<{ go: Verb<void> }>) => ({ [UI]: <button onClick={k.go}>Go</button> }));
const Words = pattern((k: PatternState<{ words: string[] }>) => ({ [UI]: <b>{k.words.length}</b> }));
const Count = pattern((k: PatternState<{ count: number }>) => ({ [UI]: <b>{k.count}</b> }));
const Link = pattern((k: PatternState<{ to: string }>) => ({ [UI]: <a href={k.to}>to</a> }));
const People = pattern((_: PatternState<{}>) => ({ [UI]: <b>{members().length}</b> }));
const Role = pattern((_: PatternState<{}>) => ({ [UI]: <b>{myRole() === "owner" ? "mine" : ""}</b> }));
const May = pattern((k: PatternState<{ go?: Verb<void> }>) => ({ [UI]: <b>{k.go === undefined ? "none" : "go"}</b> }));
const save = handler<{ detail: { value: string } }, { kept: TrustedActionWrite<Default<string, "">, typeof save, "Save", "Room"> }>(({ detail }, k) => { k.kept = detail.value; });
const Saver = pattern((k: PatternState<{ kept: TrustedActionWrite<Default<string, "">, typeof save, "Save", "Room"> }>) => ({ [UI]: <b>{k.kept}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" oncf-submit={save(k)} /></b> }));
const Outer = pattern((_: PatternState<{}>) => ({ [UI]: <p><Toggle /></p> }));
const Deep = pattern((k: PatternState<{ lines: Line[] }>) => ({ [UI]: <p><Lines lines={k.lines} /></p> }));
const Whole = pattern((k: PatternState<{ lines: Line[] }>) => ({ [UI]: <p><Toggle /><Lines lines={k.lines} /></p> }));
export default pattern((s: PatternState<State>) => ({ [UI]: <main>USE</main> }));"#;

/// The page with these elements, and only the patterns that it draws.
fn page(elements: &str) -> String {
    let mut lines: Vec<String> = vec![];
    for line in PAGE.replace("USE", elements).lines().rev() {
        let pattern = line
            .strip_prefix("const ")
            .and_then(|l| l.split_once(" = pattern("));
        if pattern.is_none_or(|(name, _)| lines.iter().any(|l| l.contains(&format!("<{name} ")))) {
            lines.push(line.into());
        }
    }
    lines.reverse();
    lines.join("\n")
}

/// The messages for a page with these elements, and the text of the element that
/// each one is at.
fn notices(elements: &str) -> Vec<(String, String)> {
    let page = page(elements);
    let response = compile_in_process(&request(&page));
    let CompileResponse::Analyzed { diagnostics, .. } = response else {
        panic!("{elements}: {response:?}")
    };
    let notices = diagnostics.into_iter().filter(|d| d.rule == "DATA-36");
    notices
        .inspect(|d| assert_eq!(d.severity, Severity::Notice))
        .map(|d| {
            let line = page.lines().nth(d.line - 1).unwrap();
            let at = &line[d.column - 1..];
            let end = at.find([' ', '/', '>']).unwrap();
            (d.message, at[..end].into())
        })
        .collect()
}

/// Only the browser has the field that one pattern keeps, and only the server can
/// draw another one, or the same one. A condition or a list around them does not
/// change that.
#[test]
fn a_page_that_cannot_draw_all_of_its_patterns_has_a_notice() {
    let list = "`Lines` gets a list";
    let toggle = "`Toggle` keeps the `PerSession` field `open`";
    for (elements, keeps, served, at) in [
        (
            "<Toggle /><Lines lines={s.lines} />",
            toggle,
            list,
            "<Toggle",
        ),
        (
            "<Lines lines={s.lines} /><Toggle />",
            toggle,
            list,
            "<Toggle",
        ),
        (
            "<Shown /><Lines lines={s.lines} />",
            "`Shown` keeps the `PerSession` field `open`",
            list,
            "<Shown",
        ),
        (
            "<Both lines={s.lines} />",
            "`Both` keeps the `PerSession` field `open`",
            "gets a list",
            "<Both",
        ),
        (
            "<Toggle /><Go go={more(s)} />",
            toggle,
            "`Go` gets a `Verb`",
            "<Toggle",
        ),
        (
            "<Toggle /><Link to={s.to} />",
            toggle,
            "`Link` shows a link, a title or an image",
            "<Toggle",
        ),
        (
            "<Toggle /><People />",
            toggle,
            "`People` reads who is in the space",
            "<Toggle",
        ),
        (
            "<Toggle /><Role />",
            toggle,
            "`Role` reads who is in the space",
            "<Toggle",
        ),
        ("<Outer /><Lines lines={s.lines} />", toggle, list, "<Outer"),
        (
            "<Toggle /><Deep lines={s.lines} />",
            toggle,
            "`Deep` gets a list",
            "<Toggle",
        ),
        (
            "{s.show && <Toggle />}<Lines lines={s.lines} />",
            toggle,
            list,
            "<Toggle",
        ),
        (
            "<Toggle />{s.lines.map((line) => <Go go={more(s)} />)}",
            toggle,
            "`Go` gets a `Verb`",
            "<Toggle",
        ),
        // The field counts also if the pattern does not use it.
        (
            "<Unused /><Lines lines={s.lines} />",
            "`Unused` keeps the `PerSession` field `open`",
            list,
            "<Unused",
        ),
        // The pattern that draws both has the notice, and the page has no other one.
        ("<Whole lines={s.lines} />", toggle, list, "<Toggle"),
    ] {
        let found = notices(elements);
        let [(message, place)] = &found[..] else {
            panic!("{elements}: {found:?}")
        };
        let start = format!("{keeps}, and {served}. ");
        assert!(message.starts_with(&start), "{elements}: {message}");
        assert_eq!(place, at, "{elements}");
    }
}

/// The pattern has a notice of its own for its control, which cannot run yet.
#[test]
fn a_reviewed_control_beside_a_tab_field_has_a_notice() {
    let own = notices("<Saver />");
    assert_eq!(own.len(), 1, "{own:?}");
    let found = notices("<Toggle /><Saver />");
    let [(message, place), control] = &found[..] else {
        panic!("{found:?}")
    };
    let start = "`Toggle` keeps the `PerSession` field `open`, and `Saver` has a field that only a reviewed control writes. ";
    assert!(message.starts_with(start), "{message}");
    assert_eq!((place.as_str(), control), ("<Toggle", &own[0]));
}

/// The browser or the server can draw all patterns of these pages.
#[test]
fn a_page_whose_patterns_have_one_host_has_no_notice() {
    for elements in [
        "<Toggle /><Shown />",
        // A page cannot pass a handler to an input that can be left out.
        "<Toggle /><May />",
        "<Lines lines={s.lines} /><Go go={more(s)} />",
        "<Shown open={s.tab} /><Lines lines={s.lines} />",
        "<Both open={s.tab} lines={s.lines} />",
        "<Toggle /><Words words={s.lines.map((line) => line.text)} />",
        "<Toggle /><Count count={s.lines.length} />",
        "<Toggle /><b>{members().length}</b><a href={s.to}>to</a>",
        "<Lines lines={s.lines} />",
    ] {
        assert_eq!(notices(elements), [], "{elements}");
    }
}
