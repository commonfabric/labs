//! The first edit of a text whose row was never stored.

use super::*;
use commonfabric_core_store::binding::Store;

const PAGE: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, generateText, handler, pattern, type PatternState, type PerSession, type PerUser, type Text, type TextRange, UI } from "@commonfabric/pattern-language";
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
  <i>{s.shared === undefined ? "none" : `${s.shared.from} to ${s.shared.to}`}</i>
  {s.marks.map((mark) => <strong>{`${mark.at.from} to ${mark.at.to}`}</strong>)}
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

/// Two people press. Both presses are stored, and each person has a text of their own.
/// A position in the text stores it, too.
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

/// The store has no history for a text that a tab keeps. A position in it is stored
/// as numbers, which later edits of the text do not move.
#[tokio::test]
async fn a_position_in_a_text_of_a_tab_is_stored_as_numbers() {
    const TAB: &str = r#"PerSession<Default<Text, "abc">>"#;
    let held = r#"s.marks.push({ word: "w", at: s.body.range(1, 2, 0) });"#;
    let shared = "s.shared = s.body.range(1, 2, 0);";
    let later = "s.shared = s.body.range(1, 2, s.body.version);";
    let own = "s.mark = s.body.range(1, 2, 0);";
    for (act, tag, expected) in [
        (held.to_string(), "strong", "1 to 2"),
        (shared.to_string(), "i", "1 to 2"),
        (format!("{INSERT} {later}"), "i", "1 to 2"),
        (own.to_string(), "i", "none"),
    ] {
        for (plan, served) in plans(TAB, &act).into_iter().zip(["engine", "directory"]) {
            let when = format!("{served} {act}");
            let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
            for (person, name) in [(0, "Act"), (1, "Act"), (1, "Count")] {
                commits(&mut app, person, name, &when).await;
            }
            for person in [0, 1] {
                app.reload(person).await;
                assert_eq!(texts(app.view(person), tag)[0], expected, "{when}");
                shows(&app, person, ["abc", "nobody", "1"], &when);
            }
            app.shutdown().await;
        }
    }
}

/// Another person has the page open and sees the position. It stays when the text
/// changes in the tab that has it, and the other person's own text stays, too.
#[tokio::test]
async fn an_open_page_shows_a_position_in_a_text_of_another_tab() {
    const TAB: &str = r#"PerSession<Default<Text, "abc">>"#;
    let act = format!(
        "if (s.shared === undefined) s.shared = s.body.range(1, 2, 0); else {{ {INSERT} }}"
    );
    for (plan, served) in plans(TAB, &act).into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for text in ["abc", "!abc", "!!abc"] {
            commits(&mut app, 0, "Act", served).await;
            // The other person's next answer comes after what the first press changed.
            commits(&mut app, 1, "Rename", served).await;
            for (person, text, name) in [(0, text, "nobody"), (1, "abc", "me")] {
                shows(&app, person, [text, name, "0"], served);
                assert_eq!(
                    texts(app.view(person), "i"),
                    ["1 to 2"],
                    "{served} {person}"
                );
            }
        }
        app.shutdown().await;
    }
}

/// The label of a typed text that also names its author is new to the space, so the
/// server runs the event twice. The edit and the position in the same event count once.
#[tokio::test]
async fn a_first_edit_beside_a_new_label_is_stored_once() {
    let typed = format!(
        r#"const type = handler<{{ value: string }}, State>((e, s) => {{
  s.marks.push({{ word: "w", at: s.body.range(1, 2, 0) }}); {INSERT}
  s.signed.push({{ word: e.value }});
}});
export default"#
    );
    let page = PAGE
        .replace("{ type Confidential", "{ type AuthoredByCurrentUser, type Confidential")
        .replace(
            "body: SCOPE;",
            "body: SCOPE; signed: Default<{ word: AuthoredByCurrentUser<string> }[], []>;",
        )
        .replace("export default", &typed)
        .replace(
            "<main>",
            r#"<main><cf-input value="" oncf-input={type(s)}/>{s.signed.map((item) => <h3>{item.word}</h3>)}"#,
        )
        .replace("ANSWER", "")
        .replace("ACT", INSERT);
    for (scope, at, reloaded) in [
        (OWN, "2 to 3", "!abc"),
        (r#"PerSession<Default<Text, "abc">>"#, "1 to 2", "abc"),
    ] {
        let plan = compile(&page.replace("SCOPE", scope));
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        let gesture = on("cf-input", "cf-input", json!({"value": "typed"}));
        let outcome = app.fire(0, gesture).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{scope}: {outcome:?}"
        );
        shows(&app, 0, ["!abc", "nobody", "0"], scope);
        for (person, text) in [(0, reloaded), (1, "abc")] {
            app.reload(person).await;
            shows(&app, person, [text, "nobody", "0"], scope);
            assert_eq!(texts(app.view(person), "strong"), [at], "{scope} {person}");
            assert_eq!(texts(app.view(person), "h3"), ["typed"], "{scope} {person}");
        }
        app.shutdown().await;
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

/// A page whose button calls another instance, which edits a person's own text.
fn calling(calls: &str) -> CompiledPlan {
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
    compile(&source)
}

/// Another instance edits a person's own text once or twice in one press.
#[tokio::test]
async fn the_first_edit_of_a_persons_own_text_can_come_from_another_instance() {
    for (calls, edited) in [
        ("item.toggle();", "!abc"),
        ("item.toggle(); item.toggle();", "!!abc"),
    ] {
        let mut app = Harness::members(calling(calls), &[1, 2], None).await;
        commits(&mut app, 1, "Note", calls).await;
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

/// Stored rows of a called instance do not fit their plan. The press that calls it is
/// refused, and another person's press is stored.
#[tokio::test]
async fn a_call_to_an_instance_with_a_damaged_row_refuses_only_its_own_press() {
    let plan = calling("item.toggle();");
    let mut app = Harness::members(plan.clone(), &[1, 2], None).await;
    commits(&mut app, 1, "Note", "before").await;
    let mut dir = app.stop().await;
    for damaged in [false, true] {
        if damaged {
            let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
            // Only the draft is of one person.
            let relations = store.read(|s| Ok(s.relations())).unwrap();
            let stored = relations.into_iter().flat_map(|relation| {
                let rows = store.read(|s| s.scan_relation(relation)).unwrap();
                rows.into_iter().map(move |row| (relation, row))
            });
            let own = stored.filter(|(_, row)| row.partition != 0);
            let [(relation, mut row)] = own.collect::<Vec<_>>().try_into().unwrap();
            row.id = [9; 32];
            store.write(|w| w.upsert(relation, &row)).unwrap();
            store.park().unwrap();
        }
        let mut app = Harness::start(dir, plan.clone(), &[1, 2]).await;
        match app.fire(1, click("Note")).await.outcome {
            Some(Outcome::Committed { .. }) => assert!(!damaged),
            Some(Outcome::Refused { reason }) => {
                assert!(damaged);
                assert_eq!(reason.class(), ReasonClass::Policy);
                commits(&mut app, 0, "Picker", "another person").await;
            }
            other => panic!("{other:?}"),
        }
        dir = app.stop().await;
    }
}

/// A field of the called instance names a row that the second press removes. A later
/// call is refused as long as such a field does not read as absent (DATA-15), and
/// another person's press is stored.
#[tokio::test]
async fn a_call_that_reads_a_removed_row_refuses_only_its_own_press() {
    for (field, name) in [
        ("chosen?: Line", "s.chosen = first;"),
        (
            "named: Default<{ line: Line }[], []>",
            "s.named.push({ line: first });",
        ),
    ] {
        let state = format!(
            "interface Line {{ text: string }}
interface Pin {{ pinned: Default<boolean, false>; lines: Default<Line[], []>; {field} }}"
        );
        let acts = format!(
            r#"const removed = s.lines.at(0);
if (removed !== undefined) {{ s.lines.remove(removed); return; }}
s.lines.push({{ text: "milk" }});
const first = s.lines.at(0);
if (first !== undefined) {{ {name} }}"#
        );
        let mut source = MEMBERS.to_string();
        for (old, new) in [
            ("interface Pin { pinned: Default<boolean, false> }", &state),
            ("s.pinned = !s.pinned;", &acts),
        ] {
            assert!(source.contains(old), "{old}");
            source = source.replace(old, new);
        }
        let mut app = Harness::members(compile(&source), &[1, 2], None).await;
        for stored in [true, true, false, false] {
            let called = app.fire(1, click("Note")).await.outcome;
            match &called {
                Some(Outcome::Committed { .. }) => assert!(stored, "{field}"),
                Some(Outcome::Refused { reason }) => {
                    assert!(
                        !stored && reason.class() == ReasonClass::Policy,
                        "{called:?}"
                    );
                }
                other => panic!("{field}: {other:?}"),
            }
            commits(&mut app, 0, "Picker", field).await;
        }
        app.shutdown().await;
    }
}
