//! The first edit of a text whose row was never stored.

use super::*;

const PAGE: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, generateText, handler, pattern, type PatternState, type PerUser, type Text, type TextRange, UI } from "@commonfabric/pattern-language";
type Own<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface State {
  body: SCOPE;
  name: PerUser<Default<string, "nobody">>;
  mark?: PerUser<TextRange>;
  marks: Default<{ word: string; at: TextRange }[], []>;
  shared?: TextRange;
  count: Default<number, 0>;
}
const act = handler<void, State>((_, s) => { ACT });
const count = handler<void, State>((_, s) => { s.count = s.count + 1; });
const rename = handler<void, State>((_, s) => { s.name = "me"; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={act(s)}>Act</button><button onClick={count(s)}>Count</button>
  <button onClick={rename(s)}>Rename</button>
  <p>{s.body}</p><b>{s.name}</b><em>{s.count}</em>ANSWER
</main> }));"#;

const INSERT: &str = r#"s.body.applyChanges([{ from: 0, to: 0, insert: "!" }]);"#;
const OWN: &str = r#"PerUser<Default<Text, "abc">>"#;

/// The same page, served by the engine and by the directory.
fn plans(scope: &str, act: &str) -> [CompiledPlan; 2] {
    let page = PAGE.replace("SCOPE", scope).replace("ACT", act);
    let answer = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;
    ["", answer].map(|answer| compile(&page.replace("ANSWER", answer)))
}

fn shows(app: &Harness, person: usize, expected: [&str; 3], when: &str) {
    let shown = ["p", "b", "em"].map(|tag| texts(app.view(person), tag));
    assert_eq!(
        shown,
        expected.map(|text| [text]),
        "person {person}: {when}"
    );
}

async fn commits(app: &mut Harness, person: usize, name: &str, when: &str) {
    let outcome = app.fire(person, click(name)).await.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{name}: {when}: {outcome:?}"
    );
}

/// Two people press before either gets an answer. Both presses are stored, and each
/// person has a text of their own. A position in the text stores it, too.
#[tokio::test]
async fn the_first_edit_of_a_persons_own_text_stores_it() {
    let name = format!(r#"s.name = "me"; {INSERT}"#);
    let twice = format!("{INSERT} {INSERT}");
    let mark = format!("{INSERT} s.mark = s.body.range(1, 2, 0);");
    let held = r#"s.marks.push({ word: "w", at: s.body.range(1, 2, 0) });"#;
    let shared = "s.shared = s.body.range(1, 2, 0);";
    let private = r#"PerUser<Own<Default<Text, "abc">>>"#;
    for (scope, act, first, second, named) in [
        (OWN, INSERT, "!abc", "!!abc", "nobody"),
        (private, INSERT, "!abc", "!!abc", "nobody"),
        (OWN, r#"s.body = "new";"#, "new", "new", "nobody"),
        (OWN, &*name, "!abc", "!!abc", "me"),
        (OWN, &*twice, "!!abc", "!!!!abc", "nobody"),
        (OWN, &*mark, "!abc", "!!abc", "nobody"),
        (OWN, held, "abc", "abc", "nobody"),
        (OWN, shared, "abc", "abc", "nobody"),
        (r#"PerUser<Default<Text, "">>"#, INSERT, "!", "!!", "nobody"),
    ] {
        for (plan, served) in plans(scope, act).into_iter().zip(["engine", "directory"]) {
            let when = format!("{served} {scope} {act}");
            let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
            let before = texts(app.view(1), "p")[0].to_string();
            let presses = [(0, "Act"), (1, "Count")].map(|(n, name)| app.submit(n, click(name)));
            for press in presses {
                let outcome = app.settle(press).await.outcome;
                assert!(
                    matches!(outcome, Some(Outcome::Committed { .. })),
                    "{when}: {outcome:?}"
                );
            }
            shows(&app, 0, [first, named, "1"], &when);
            shows(&app, 1, [&before, "nobody", "1"], &when);
            commits(&mut app, 0, "Act", &when).await;
            commits(&mut app, 0, "Count", &when).await;
            app.reload(0).await;
            shows(&app, 0, [second, named, "2"], &when);
            shows(&app, 1, [&before, "nobody", "2"], &when);
            app.shutdown().await;
        }
    }
}

/// The row can have been stored by another handler before the first edit.
#[tokio::test]
async fn the_first_edit_of_a_text_in_a_stored_row_keeps_its_other_fields() {
    for (plan, served) in plans(OWN, INSERT).into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for name in ["Rename", "Act"] {
            commits(&mut app, 0, name, served).await;
        }
        shows(&app, 0, ["!abc", "me", "0"], served);
        app.shutdown().await;
    }
}

/// Another instance edits a person's own text once or twice in one press.
#[tokio::test]
async fn the_first_edit_of_a_persons_own_text_can_come_from_another_instance() {
    for (calls, edited) in [
        ("item.toggle();", "!abc"),
        ("item.toggle(); item.toggle();", "!!abc"),
    ] {
        let mut source = MEMBERS.to_string();
        for (old, new) in [
            ("type Default,", "type Default, type Text,"),
            (
                "pinned: Default<boolean, false> }",
                r#"pinned: Default<boolean, false>; draft: PerUser<Default<Text, "abc">> }"#,
            ),
            (
                "s.pinned = !s.pinned;",
                r#"s.draft.applyChanges([{ from: 0, to: 0, insert: "!" }]);"#,
            ),
            (r#"{s.pinned ? "Pinned" : "Note"}"#, "{s.draft}"),
            ("item.toggle();", calls),
        ] {
            assert!(source.contains(old), "{old}");
            source = source.replace(old, new);
        }
        let mut app = Harness::members(compile(&source), &[1, 2], None).await;
        let pressed = app.fire(1, click("Note")).await;
        assert!(
            matches!(pressed.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            pressed.outcome
        );
        app.reload(1).await;
        for (person, text) in [(0, "abc"), (1, edited)] {
            assert_eq!(
                texts(app.view(person), "strong")[0],
                text,
                "{calls} {person}"
            );
        }
        app.shutdown().await;
    }
}
