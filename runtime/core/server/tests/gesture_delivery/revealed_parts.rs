//! A press that opens a part of a page whose view the server finishes.

use super::*;

/// The outside link makes the server finish the view. `PART` appears while the
/// tab's `asked` is set.
const PAGE: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI } from "@commonfabric/pattern-language";
interface State { asked: PerSession<Default<boolean, false>>; closed: PerSession<Default<boolean, false>>; count: PerSpace<Default<number, 3>>; site: PerSpace<Default<string, "https://example.org/">> }
const ask = handler<void, State>((_, s) => { s.asked = !s.asked; });
const LOUD = "color:#c4321f";
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={ask(s)}>Ask</button><a href={s.site}>Site</a>
  PART
</main> }));"#;

fn page(part: &str) -> CompiledPlan {
    compile(&PAGE.replace("PART", part))
}

/// Presses the button and returns what `tag` shows before the answer and
/// after it: its style, its title and its text.
async fn revealed(part: &str, tag: &str) -> [Vec<[String; 3]>; 2] {
    let mut app = Harness::install(page(part), &[1]).await;
    let shown = |app: &Harness| {
        let elements = app.view(0).all(tag);
        let shown = elements.map(|element| {
            let of = |name| element.attributes.get(name).cloned().unwrap_or_default();
            [of("style"), of("title"), element.text.clone()]
        });
        shown.collect::<Vec<_>>()
    };
    let submitted = app.submit(0, click("Ask"));
    let before = shown(&app);
    app.settle(submitted).await;
    let after = shown(&app);
    app.shutdown().await;
    [before, after]
}

/// The part shows nothing that only the server knows.
#[tokio::test]
async fn a_revealed_part_has_its_constants() {
    for (part, title) in [
        (
            r#"{s.asked ? <p style={LOUD}>Press again.</p> : null}"#,
            "",
        ),
        (
            r#"{s.asked ? <p style={LOUD}>{s.closed ? "" : "Press again."}</p> : null}"#,
            "",
        ),
        (
            r#"{s.asked ? <div>{s.closed ? null : <p style={LOUD}>Press again.</p>}</div> : null}"#,
            "",
        ),
        (
            r#"{s.asked ? <p style={LOUD} title={s.closed ? undefined : "Hint"}>Press again.</p> : null}"#,
            "Hint",
        ),
        (
            r#"{s.asked ? <p style={s.closed ? undefined : LOUD}>Press again.</p> : null}"#,
            "",
        ),
    ] {
        let [before, after] = revealed(part, "p").await;
        let shown = ["color:#c4321f", title, "Press again."].map(String::from);
        assert_eq!(after, [shown], "{part}");
        assert_eq!(before, after, "{part}");
    }
}

/// The server has not sent the value of a column that no open part shows.
#[tokio::test]
async fn a_part_with_a_value_of_the_server_waits_for_it() {
    let part = r#"{s.asked ? <p style={LOUD}>{`Count ${s.count}`}</p> : <b>Not yet.</b>}"#;
    let [before, after] = revealed(part, "p").await;
    assert_eq!(after, [["color:#c4321f", "", "Count 3"].map(String::from)]);
    assert!(before.is_empty(), "{before:?}");
}
