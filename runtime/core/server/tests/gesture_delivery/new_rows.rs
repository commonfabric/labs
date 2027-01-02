//! Presses on a row that an earlier press of the same person creates, sent
//! before the answer to that press is there. The page of an older build sends
//! them like this. In a page of today such a press waits (CLIENT-141).

use super::*;
use commonfabric_core_server::protocol::{ClientMessage, EventMessage, ServerMessage};
use commonfabric_core_store::schema::{outcome::Disposition, projection::Place};
use futures_util::SinkExt;
use tokio_tungstenite::tungstenite::Message;

/// `ADD` is the body of the handler that creates rows and chooses one of them.
/// Closing the list changes what that body does.
const LINES: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, type PerUser, UI } from "@commonfabric/pattern-language";
interface Line { text: string; struck?: string }
interface State {
  open: Default<boolean, true>;
  lines: SCOPE<Default<Line[], []>>;
  chosen?: PerSession<Line>;
}
const close = handler<void, State>((_, s) => { s.open = false; });
const add = handler<void, State>((_, s) => {
  const put = (text: string) => { s.lines.push({ text }); };
  ADD
});
const strike = handler<void, Pick<State, "lines" | "chosen">>((_, s) => {
  const line = s.chosen;
  if (line !== undefined) line.struck = "struck";
});
const mark = handler<{ line: Line }, Pick<State, "lines">>(({ line }) => {
  line.struck = "struck";
});
export default pattern((s: PatternState<State>) => {
  const marked = mark(s);
  return { [UI]: <main>
    <button onClick={add(s)}>Add</button><button onClick={close(s)}>Close</button>
    <button onClick={strike(s)}>Strike</button><i>{s.open ? "open" : "closed"}</i>
    {s.lines.map((line) => <div>
      <p>{line.text}:{line.struck}</p><button onClick={() => marked({ line })}>Mark</button>
    </div>)}
  </main> };
});"#;

const CHOOSE: &str = r#"s.chosen = s.lines.find((line) => line.text === "mine");"#;

fn lines(scope: &str, add: &str) -> String {
    LINES.replace("SCOPE", scope).replace("ADD", add)
}

// The list can already contain a committed row called "mine". The name
// in a second press must refer to the row created by the pending press.
const CHOOSE_NEW: &str = r#"s.chosen = s.lines.findLast((line) => line.text === "mine");"#;

/// Whether another person closes the list before the first press arrives.
#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Kept,
    Closed,
}

/// Presses Add and then Strike without waiting, and settles both.
async fn press_twice(scope: &str, add: &str, list: List) -> (Harness, Delivery) {
    let mut app = Harness::install(compile(&lines(scope, add)), &[1, 2]).await;
    app.never_waits(1);
    let added = app.submit(1, click("Add"));
    let pressed = app.submit(1, click("Strike"));
    if list == List::Closed {
        app.fire(0, click("Close")).await;
    }
    let answer = app.settle(added).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    assert!(
        !app.view(1).refused,
        "{add}: the second press has no answer"
    );
    let answer = app.settle(pressed).await;
    (app, answer)
}

/// The second press uses the choice that came back with the first answer.
#[tokio::test]
async fn a_press_that_waited_names_the_row_that_the_server_chose() {
    let add = format!(r#"if (s.open) {{ put("mine"); {CHOOSE} }} else put("late");"#);
    let source = lines("PerSpace", &add);
    for (list, line) in [(List::Kept, "mine:struck"), (List::Closed, "late:")] {
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        let added = app.submit(1, click("Add"));
        let pressed = app.submit(1, click("Strike"));
        assert!(pressed.event.is_none(), "{list:?}");
        if list == List::Closed {
            app.fire(0, click("Close")).await;
        }
        app.settle(added).await;
        let answer = app.settle(pressed).await.outcome;
        assert!(
            matches!(answer, Some(Outcome::Committed { .. })),
            "{list:?}: {answer:?}"
        );
        assert!(!app.view(1).refused, "{list:?}");
        assert_eq!(texts(app.view(1), "p"), [line], "{list:?}");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn the_directory_resolves_a_new_row_only_for_the_tab_that_added_it() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let plan = compile(&lines("PerSpace", &format!(r#"put("mine"); {CHOOSE}"#)));
    let signers = [1, 1];
    let dir = Harness::seed(&plan, &signers);
    let count = Arc::new(AtomicUsize::new(0));
    let policy = commonfabric_core_server::directory::CreationPolicy {
        force_directory: Some(count.clone()),
        ..Default::default()
    };
    let mut app = Harness::start_with_policy(dir, plan, &signers, Some(policy)).await;
    app.never_waits(0);
    let added = app.submit(0, click("Add"));
    let pressed = app.submit(0, click("Strike"));
    let dependencies = pressed.event.as_ref().unwrap().dependencies.clone();
    assert_eq!(
        dependencies,
        [added.event.as_ref().unwrap().client_event_id.clone()]
    );
    assert!(matches!(
        app.settle(added).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    let answer = app.settle(pressed).await;
    assert!(
        matches!(answer.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        answer.outcome
    );
    assert_eq!(texts(app.view(0), "p"), ["mine:struck"]);
    let mut other = app.submit(1, click("Close"));
    other.event.as_mut().unwrap().dependencies = dependencies;
    let result = app.settle(other).await;
    assert!(
        matches!(result.outcome, Some(Outcome::Rejected { reason } | Outcome::Refused { reason }) if reason.class() == ReasonClass::Dependency)
    );
    assert_eq!(count.load(Ordering::Relaxed), 3);
    app.shutdown().await;
}

/// The person is told that the press did not count, and it changed no row.
fn refused(app: &Harness, answer: &Delivery, class: ReasonClass, name: &str) {
    let Some(Outcome::Refused { reason }) = &answer.outcome else {
        panic!("{name}: {:?}", answer.outcome);
    };
    assert_eq!(reason.class(), class, "{name}");
    assert!(app.view(1).refused, "{name}");
    for viewer in 0..2 {
        let lines = texts(app.view(viewer), "p");
        assert!(!lines.iter().any(|line| line.contains("struck")), "{name}");
    }
}

#[tokio::test]
async fn a_press_on_a_new_row_reaches_no_other_row() {
    for scope in ["PerSpace", "PerUser"] {
        for choose in ["s.chosen = s.lines.at(-1);", CHOOSE] {
            let add = format!(r#"if (s.open) {{ put("mine"); {choose} }} else put("late");"#);
            let name = format!("{scope} {choose}");
            let (app, answer) = press_twice(scope, &add, List::Kept).await;
            assert!(!app.view(1).refused, "{name}: {:?}", answer.outcome);
            assert_eq!(texts(app.view(1), "p"), ["mine:struck"], "{name}");
            app.shutdown().await;
            // The server's run put another row where the page expected this one.
            let (mut app, answer) = press_twice(scope, &add, List::Closed).await;
            refused(&app, &answer, ReasonClass::Evidence, &name);
            assert_eq!(texts(app.view(1), "p"), ["late:"], "{name}");
            app.fire(1, click("Mark")).await;
            assert_eq!(texts(app.view(1), "p"), ["late:struck"], "{name}");
            app.shutdown().await;
        }
    }
}

/// The browser can take a press later than the person made it. By then another
/// person can have closed the list, and the server can have answered the first
/// press. The held press is on a button that reads the row that the first press
/// chose.
#[tokio::test]
async fn a_held_press_reaches_no_row_in_another_place() {
    let mut found = vec![];
    let mut expected = vec![];
    for (late, rows) in [
        (r#"put("late")"#, ["late:"].as_slice()),
        // The page did not expect a second row.
        (r#"{ put("other"); put("late"); }"#, &["other:", "late:"]),
    ] {
        let add = format!(r#"if (s.open) put("mine"); else {late}; s.chosen = s.lines.at(-1);"#);
        let source = lines("PerSpace", &add);
        for button in ["Strike", "Mark"] {
            for list in [List::Kept, List::Closed] {
                for answered in [false, true] {
                    let mut app = Harness::install(compile(&source), &[1, 2]).await;
                    // Strike reads the tab's choice. Exercise immediate submission
                    // here. A waiting press uses the answer under CLIENT-141.
                    if button == "Strike" {
                        app.never_waits(1);
                    }
                    let added = app.submit(1, click("Add"));
                    let held = app.make(1, click(button));
                    if list == List::Closed {
                        app.fire(0, click("Close")).await;
                    }
                    let pressed = if answered {
                        app.settle(added).await;
                        app.submit_made(held)
                    } else {
                        let pressed = app.submit_made(held);
                        app.settle(added).await;
                        pressed
                    };
                    let refused = pressed.predicted.refused;
                    app.settle(pressed).await;
                    let view = app.view(1);
                    let refused = refused || view.refused;
                    let case = (late, button, list, answered);
                    found.push((case, texts(view, "p"), refused));
                    let rows: &[&str] = match list {
                        List::Kept => &["mine:struck"],
                        List::Closed => rows,
                    };
                    let rows = rows.iter().map(|row| (*row).to_owned()).collect::<Vec<_>>();
                    expected.push((case, rows, list == List::Closed));
                    app.shutdown().await;
                }
            }
        }
    }
    assert_eq!(found, expected);
}

/// The name of a new row does not count the rows before it.
#[tokio::test]
async fn a_press_finds_its_row_after_a_skipped_one() {
    let add = format!(r#"if (s.open) put("first"); put("mine"); {CHOOSE}"#);
    for (list, lines) in [
        (List::Kept, ["first:", "mine:struck"].as_slice()),
        (List::Closed, &["mine:struck"]),
    ] {
        let (app, answer) = press_twice("PerSpace", &add, list).await;
        assert!(!app.view(1).refused, "{list:?}: {:?}", answer.outcome);
        assert_eq!(texts(app.view(1), "p"), lines, "{list:?}");
        app.shutdown().await;
    }
}

/// A count or a text does not say which pass of a loop created the row.
#[tokio::test]
async fn a_row_of_a_loop_cannot_be_named_before_the_answer() {
    for (add, kept, closed) in [
        (
            r#"for (let i = s.open ? 0 : 1; i < 3; i++) put(i === 1 ? "mine" : "other");"#,
            "other: mine:struck other:",
            "mine:struck other:",
        ),
        (
            r#"for (const text of ["other", "mine", "last"]) if (s.open || text !== "other") put(text);"#,
            "other: mine:struck last:",
            "mine:struck last:",
        ),
    ] {
        let add = add.to_owned() + CHOOSE;
        for (list, lines) in [(List::Kept, kept), (List::Closed, closed)] {
            let (mut app, answer) = press_twice("PerSpace", &add, list).await;
            refused(&app, &answer, ReasonClass::Evidence, &add);
            // The same press reaches the row once the answer is there.
            app.fire(1, click("Strike")).await;
            assert_eq!(texts(app.view(1), "p").join(" "), lines, "{add}");
            app.shutdown().await;
        }
    }
}

/// The server adds rows, and the connection is lost with its answer. Another
/// person then closes the list, so the page predicts other rows than the server
/// added. The stored answer has no session values (CLIENT-54), so the choice
/// is the page's own. It must not become a row that the page did not choose.
#[tokio::test]
async fn a_choice_becomes_no_other_row_when_the_stored_answer_comes() {
    let looped =
        r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") put(text);"#;
    let skipped = r#"if (s.open) put("other"); put("mine");"#;
    let branch = r#"put(s.open ? "other" : "mine");"#;
    let both = ["other:", "mine:struck"].as_slice();
    let mut wrong = vec![];
    for (add, kept) in [(looped, both), (skipped, both), (branch, &["other:"][..])] {
        for list in [List::Kept, List::Closed] {
            let source = lines("PerSpace", &format!("{add} {CHOOSE}"));
            let mut app = Harness::install(compile(&source), &[1, 2]).await;
            let added = app.submit(1, click("Add"));
            app.lose_reply(&added).await;
            app.shows(0, "other:").await;
            if list == List::Closed {
                app.fire(0, click("Close")).await;
            }
            let answer = app.settle(added).await;
            assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
            app.fire(1, click("Strike")).await;
            let shown = texts(app.view(1), "p");
            let right = match list {
                List::Kept => shown == kept,
                // The page cannot tell which row it chose, so it chose none.
                List::Closed => !shown.iter().any(|line| line.contains("struck")),
            };
            if !right {
                wrong.push(format!("{list:?} {add}: {shown:?}"));
            }
            app.shutdown().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Shows what the tab holds after a press that creates rows. `ADD` is the body
/// of the handler that the root calls, and a child calls as well.
const CHOICES: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI, type Verb } from "@commonfabric/pattern-language";
interface Line { text: string; at?: number }
interface State {
  open: Default<boolean, true>;
  lines: PerSpace<Default<Line[], []>>;
  chosen?: PerSession<Line>;
  picked: PerSession<Default<Line | null, null>>;
  draft: PerSession<Default<string, "typed">>;
  mode: PerSession<Default<string, "view">>;
}
const close = handler<void, State>((_, s) => { s.open = false; });
const rename = handler<void, State>((_, s) => { for (const line of s.lines) line.text = line.text + "!"; });
const first = handler<void, State>((_, s) => { s.lines.push({ text: "first" }); s.chosen = s.lines.at(-1); });
const add = handler<{}, State>((_, s, { time }) => { ADD });
const strike = handler<void, State>((_, s) => {
  const { chosen, picked } = s;
  if (chosen !== undefined) chosen.text = chosen.text + " chosen";
  if (picked !== null) picked.text = picked.text + " picked";
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button><button onClick={close(s)}>Close</button>
    <button onClick={rename(s)}>Rename</button><button onClick={first(s)}>First</button>
    <button onClick={strike(s)}>Strike</button>
    <i>{s.open ? "open" : "closed"}</i>{s.lines.map((line) => <p>{line.text}</p>)}
    <b>{s.chosen?.text ?? "none"}</b><em>{s.mode}</em><strong>{s.draft}</strong>
  </main>,
}));"#;

fn choices(add: &str) -> CompiledPlan {
    compile(&CHOICES.replace("ADD", add))
}

/// A projected part receives the state the page shows and sends it with
/// the press. The page has no stored copy of `open` to read on replay.
fn child_choices(add: &str) -> CompiledPlan {
    let bar = r#"
const Bar = pattern((s: PatternState<{ open: boolean; press: Verb<{ open: boolean }> }>) => ({
  [UI]: <nav><button onClick={() => s.press({ open: s.open })}>Child</button></nav>,
}));
export default pattern"#;
    let source = CHOICES
        .replace("export default pattern", bar)
        .replace(
            "handler<{}, State>((_, s,",
            "handler<{ open: boolean }, State>(({ open }, s,",
        )
        .replace(
            "<button onClick={add(s)}>Add</button>",
            "<Bar open={s.open} press={add(s)} />",
        )
        .replace("ADD", add);
    compile(&source)
}

/// Chooses the last row in an optional field and in one that can be null.
const HOLD: &str = r#"
  const line = s.lines.at(-1);
  if (line !== undefined) { s.chosen = line; s.picked = line; }
  s.mode = "edit"; s.draft = "";"#;

/// Loses the answer to a press on `button` that creates rows, lets another
/// person press `other`, and waits for the stored answer. Gives the mode and the
/// draft of the tab, and all lines after a press that changes the held ones.
async fn held_after(
    plan: CompiledPlan,
    button: &str,
    earlier: bool,
    other: Option<(&str, &str)>,
) -> String {
    let mut app = Harness::install(plan, &[1, 2]).await;
    if earlier {
        app.fire(1, click("First")).await;
        assert_eq!(app.view(1).one("b").text, "first");
    }
    let added = app.submit(1, click(button));
    if button == "Child" {
        // The part supplies the argument even when the page handles the press.
        let event = added.event.as_ref().unwrap();
        let statement =
            commonfabric_core_protocol::statement::Statement::decode(&event.statement).unwrap();
        assert_eq!(statement.provenance.arguments.len(), 1);
    }
    app.lose_reply(&added).await;
    if let Some((button, shown)) = other {
        app.fire(0, click(button)).await;
        app.shows(1, shown).await;
    }
    let answer = app.settle(added).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    let [mode, draft] = ["em", "strong"].map(|tag| app.view(1).one(tag).text.clone());
    app.fire(1, click("Strike")).await;
    let lines = texts(app.view(0), "p").join(", ");
    app.shutdown().await;
    format!("{mode} {draft:?}: {lines}")
}

/// Every way of holding a row forgets it. The other values of the press stay,
/// and the row from before the press does not come back beside them.
#[tokio::test]
async fn a_tab_forgets_a_new_row_that_it_cannot_find_again() {
    let add = format!(
        r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") s.lines.push({{ text }}); {HOLD}"#
    );
    let mut wrong = vec![];
    for (earlier, before) in [(false, ""), (true, "first, ")] {
        let close = Some(("Close", "closed"));
        for (button, other, held) in [
            ("Add", None, true),
            ("Add", close, false),
            // The part sent the value of `open` shown at the press.
            ("Child", None, true),
            ("Child", close, true),
        ] {
            let plan = if button == "Child" {
                child_choices(&add.replace("s.open", "open"))
            } else {
                choices(&add)
            };
            let after = held_after(plan, button, earlier, other).await;
            let marks = if held { " chosen picked" } else { "" };
            if after != format!("edit \"\": {before}other, mine{marks}") {
                wrong.push(format!("{earlier} {button} {other:?}: {after}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Somebody else's change to a new row does not make it another row.
#[tokio::test]
async fn a_tab_keeps_a_new_row_that_somebody_changed_before_the_answer() {
    let add = format!(r#"s.lines.push({{ text: "mine" }}); {HOLD}"#);
    let after = held_after(choices(&add), "Add", false, Some(("Rename", "mine!"))).await;
    assert_eq!(after, r#"edit "": mine! chosen picked"#);
}

/// Every run of the page has the time of the press.
#[tokio::test]
async fn a_tab_keeps_a_new_row_that_holds_the_time() {
    let add = format!(r#"s.lines.push({{ text: "mine", at: time }}); {HOLD}"#);
    for other in [None, Some(("Close", "closed"))] {
        let after = held_after(choices(&add), "Add", false, other).await;
        assert_eq!(after, r#"edit "": mine chosen picked"#, "{other:?}");
    }
}

/// Another person closes the list before the press arrives. The page runs the
/// press again when it learns this, and creates other rows than before. It then
/// holds none of them, also where the press created only one row each time.
#[tokio::test]
async fn a_tab_holds_no_new_row_after_two_different_runs() {
    let one = r#"s.lines.push({ text: s.open ? "mine" : "late" });"#;
    let two = r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") s.lines.push({ text });"#;
    let arms =
        r#"if (s.open) s.lines.push({ text: "mine" }); else s.lines.push({ text: "late" });"#;
    let mut wrong = vec![];
    let none = r#"if (!s.open) s.lines.push({ text: "late" });"#;
    for (add, expected) in [(one, "late"), (two, "mine"), (arms, "late"), (none, "late")] {
        let mut app = Harness::install(choices(&format!("{add} {HOLD}")), &[1, 2]).await;
        let added = app.submit(1, click("Add"));
        app.fire(0, click("Close")).await;
        app.lose_reply(&added).await;
        app.settle(added).await;
        app.fire(1, click("Strike")).await;
        let lines = texts(app.view(0), "p");
        if lines != [expected] {
            wrong.push(format!("{add} {lines:?}"));
        }
        app.shutdown().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A tab that knows only its own choice never transfers it to another row.
/// A tab that receives the committed list has the server's choice (CLIENT-143).
#[tokio::test]
async fn an_entry_of_a_tabs_list_names_no_row_that_the_tab_did_not_choose() {
    let add = r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") s.lines.push({ text });
  const line = s.lines.at(0);
  if (line !== undefined) s.marks.push({ line });"#;
    let mut source = CHOICES.replace("ADD", add);
    for (part, with_list) in [
        (
            "interface State {",
            "interface Mark { line: Line }\ninterface State {\n  marks: PerSession<Default<Mark[], []>>;",
        ),
        (
            "  const { chosen, picked } = s;",
            r#"  const mark = s.marks.at(0);
  if (mark !== undefined) mark.line.text = mark.line.text + " marked";
  const { chosen, picked } = s;"#,
        ),
    ] {
        assert_eq!(source.matches(part).count(), 1);
        source = source.replace(part, with_list);
    }
    for older in [true, false] {
        let closed: &[&str] = if older { &["mine"] } else { &["mine marked"] };
        for (list, lines) in [
            (List::Kept, ["other marked", "mine"].as_slice()),
            (List::Closed, closed),
        ] {
            let mut app = Harness::install(compile(&source), &[1, 2]).await;
            if older {
                app.reopen_older().await;
            }
            let added = app.submit(1, click("Add"));
            if list == List::Closed {
                app.fire(0, click("Close")).await;
            }
            let answer = app.settle(added).await;
            assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
            let strike = app.fire(1, click("Strike")).await;
            assert!(matches!(strike.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(texts(app.view(0), "p"), lines, "{list:?} {older}");
            app.shutdown().await;
        }
    }
}

/// An ordinary press, from the page itself and from a pattern within it.
#[tokio::test]
async fn a_tab_keeps_the_new_row_that_an_ordinary_press_chose() {
    let add = format!(r#"s.lines.push({{ text: "mine" }}); {HOLD}"#);
    for (button, plan) in [("Add", choices(&add)), ("Child", child_choices(&add))] {
        let mut app = Harness::install(plan, &[1, 2]).await;
        app.fire(1, click(button)).await;
        app.fire(1, click("Strike")).await;
        let lines = texts(app.view(0), "p");
        assert_eq!(lines, ["mine chosen picked"], "{button}");
        app.shutdown().await;
    }
}

/// The part writes a field that the page does not hold. The committed
/// press still changes the tab when the handler reads no stored value.
#[tokio::test]
async fn a_part_keeps_the_tabs_edits_beside_a_write_to_an_omitted_field() {
    let plan = child_choices(r#"s.open = false; s.mode = "edit"; s.draft = "";"#);
    let mut app = Harness::install(plan, &[1, 2]).await;
    let press = app.submit(1, click("Child"));
    app.lose_reply(&press).await;
    let answer = app.settle(press).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("i").text, "closed");
    assert_eq!(app.view(1).one("em").text, "edit");
    assert_eq!(app.view(1).one("strong").text, "");
    assert_eq!(app.view(0).one("em").text, "view");
    app.shutdown().await;
}

/// A local press can copy a choice that the first press has not settled yet.
#[tokio::test]
async fn a_tab_copies_a_new_row_only_when_the_server_created_the_same_one() {
    let source = CHOICES
        .replace(
            "ADD",
            r#"s.lines.push({ text: s.open ? "mine" : "late" }); s.chosen = s.lines.at(-1);"#,
        )
        .replace(
            "const strike =",
            r#"const copy = handler<void, Pick<State, "chosen" | "picked" | "mode">>((_, s) => {
          const line = s.chosen;
          if (line !== undefined) { s.picked = line; s.mode = "copied"; }
        });
        const strike ="#,
        )
        .replace(
            "<button onClick={strike(s)}>",
            "<button onClick={copy(s)}>Copy</button><button onClick={strike(s)}>",
        );
    let separate = source.replace(
        r#"s.lines.push({ text: s.open ? "mine" : "late" });"#,
        r#"if (s.open) s.lines.push({ text: "mine" }); else s.lines.push({ text: "late" });"#,
    );
    for (source, list, expected) in [
        (&source, List::Kept, "mine chosen picked"),
        (&source, List::Closed, "late"),
        (&separate, List::Closed, "late"),
    ] {
        let mut app = Harness::install(compile(source), &[1, 2]).await;
        let added = app.submit(1, click("Add"));
        let copied = app.submit(1, click("Copy"));
        // Displaying the mode can require a view refresh. The copy itself
        // must have happened in this tab before any reply.
        let refresh = commonfabric_core_exec::client::views::REFRESH.0;
        assert!(
            copied.event.as_ref().is_none_or(|e| e.handler == refresh),
            "{:?}",
            copied.event
        );
        assert_eq!(app.view(1).one("em").text, "copied");
        app.settle(copied).await;
        if list == List::Closed {
            app.fire(0, click("Close")).await;
            app.shows(1, "closed").await;
        }
        app.lose_reply(&added).await;
        app.settle(added).await;
        assert_eq!(app.view(1).one("em").text, "copied");
        let strike = app.fire(1, click("Strike")).await;
        assert!(
            matches!(strike.outcome, Some(Outcome::Committed { .. })),
            "{list:?}: {:?}",
            strike.outcome
        );
        assert_eq!(texts(app.view(0), "p"), [expected], "{list:?}");
        app.shutdown().await;
    }
}

/// The second press waits for the answer that the connection lost.
#[tokio::test]
async fn a_waiting_press_strikes_no_row_that_it_did_not_choose() {
    let looped =
        r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") put(text);"#;
    let skipped = r#"if (s.open) put("other"); put("mine");"#;
    for (add, immediate) in [
        (looped, true),
        (skipped, true),
        (looped, false),
        (skipped, false),
    ] {
        let source = lines("PerSpace", &format!("{add} {CHOOSE}"));
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        if immediate {
            app.never_waits(1);
        }
        let added = app.submit(1, click("Add"));
        let pressed = app.submit(1, click("Strike"));
        assert_eq!(pressed.event.is_some(), immediate);
        let id = &added.event.as_ref().unwrap().client_event_id;
        let session = id[..id.len() - 8].to_vec();
        app.lose_reply(&added).await;
        app.shows(0, "other:").await;
        app.fire(0, click("Close")).await;
        app.settle(added).await;
        let other = |app: &Harness| texts(app.view(1), "p").first().cloned();
        assert_eq!(other(&app).as_deref(), Some("other:"), "{add}");
        let answer = app.settle(pressed).await;
        assert_eq!(other(&app).as_deref(), Some("other:"), "{add}");
        if !immediate {
            if let Some(event) = &answer.submission.event {
                assert!(event.client_event_id.starts_with(&session));
            }
        } else if add == looped {
            refused(&app, &answer, ReasonClass::Evidence, add);
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn each_press_that_waits_for_a_refused_one_is_refused() {
    let add = format!(r#"if (!s.open) throw new Error("closed"); put("mine"); {CHOOSE}"#);
    let mut app = Harness::install(compile(&lines("PerSpace", &add)), &[1, 2]).await;
    app.never_waits(1);
    let added = app.submit(1, click("Add"));
    let waiting = [(); 2].map(|()| app.submit(1, click("Strike")));
    app.fire(0, click("Close")).await;
    // The page tells it with the answer to the first press.
    let answer = app.settle(added).await;
    refused(&app, &answer, ReasonClass::Handler, "add");
    for pressed in waiting {
        let answer = app.settle(pressed).await;
        let expected = Reason::new(ReasonClass::Dependency);
        assert_eq!(answer.outcome, Some(Outcome::Refused { reason: expected }));
    }
    assert!(texts(app.view(1), "p").is_empty());
    app.shutdown().await;
}

/// The page keeps both presses while its connection is replaced.
#[tokio::test]
async fn a_press_on_a_new_row_survives_a_new_connection() {
    let add = format!(r#"if (s.open) {{ put("mine"); {CHOOSE} }} else put("late");"#);
    let source = lines("PerSpace", &add);
    for (list, line) in [(List::Kept, "mine:struck"), (List::Closed, "late:")] {
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        app.never_waits(1);
        let added = app.submit(1, click("Add"));
        let pressed = app.submit(1, click("Strike"));
        if list == List::Closed {
            app.fire(0, click("Close")).await;
        }
        app.lose_reply(&added).await;
        app.settle(added).await;
        let answer = app.settle(pressed).await;
        assert_eq!(texts(app.view(1), "p"), [line]);
        if list == List::Closed {
            refused(&app, &answer, ReasonClass::Evidence, "a new connection");
        }
        app.shutdown().await;
    }
}

/// Where the name of a row that `event` creates starts in `bytes`. The event is
/// followed by the site and by the number.
fn name(bytes: &[u8], event: &[u8]) -> std::ops::Range<usize> {
    let start = bytes.windows(event.len()).position(|part| part == event);
    let start = start.expect("the name of a new row") - 4;
    start..start + 4 + event.len() + 32 + 8
}

/// Turns a press on a stored row into the same press on a new row of `event`.
fn on_new_row(press: &mut EventMessage, row: &[u8], event: &[u8], name: &[u8]) {
    let arguments = &mut press.arguments;
    let at = arguments.windows(row.len()).position(|part| part == row);
    let at = at.expect("a press on the stored row");
    arguments.splice(at..at + row.len(), name.iter().copied());
    // The tag stands before the relation. A stored row has another one.
    assert_eq!(std::mem::replace(&mut arguments[at - 5], 20), 10);
    press.dependencies = vec![event.to_vec()];
}

/// The identifier of the one row that a committed event created.
fn created(outcome: &Option<Outcome>) -> [u8; 32] {
    let Some(Outcome::Committed { allocations }) = outcome else {
        panic!("{outcome:?}")
    };
    // One row, with its site and its ordinal. An answer states no place.
    assert_eq!(allocations[..4], 1u32.to_le_bytes());
    assert_eq!(allocations[36..44], [0; 8]);
    allocations[44..].try_into().unwrap()
}

#[tokio::test]
async fn an_event_field_that_holds_a_new_row_reaches_no_other_row() {
    let source = lines("PerSpace", r#"if (s.open) put("mine"); else put("late");"#);
    for list in [List::Kept, List::Closed] {
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        app.fire(1, click("Add")).await;
        let added = app.submit(1, click("Add"));
        assert_eq!(texts(app.view(1), "p"), ["mine:", "mine:"]);
        let pressed = app.submit(1, click("Mark").nth(1));
        assert_eq!(texts(app.view(1), "p"), ["mine:", "mine:struck"]);
        if list == List::Closed {
            app.fire(0, click("Close")).await;
        }
        app.settle(added).await;
        let answer = app.settle(pressed).await;
        if list == List::Kept {
            assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(texts(app.view(0), "p"), ["mine:", "mine:struck"]);
            assert_eq!(texts(app.view(1), "p"), ["mine:", "mine:struck"]);
        } else {
            refused(&app, &answer, ReasonClass::Evidence, "an event field");
            assert_eq!(texts(app.view(1), "p"), ["mine:", "late:"]);
        }
        app.shutdown().await;
    }
}

/// A page of an older build sends the ordinal alone.
#[tokio::test]
async fn a_name_without_a_place_is_refused() {
    let add = format!(r#"if (s.open) {{ put("mine"); {CHOOSE} }} else put("late");"#);
    let source = lines("PerSpace", &add);
    for list in [List::Kept, List::Closed] {
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        app.never_waits(1);
        let added = app.submit(1, click("Add"));
        let mut pressed = app.submit(1, click("Strike"));
        let event = pressed.event.as_mut().unwrap();
        let number = name(&event.session_values, &event.dependencies[0]).end - 8;
        assert_ne!(event.session_values[number + 7], 0);
        event.session_values[number..number + 8].fill(0);
        if list == List::Closed {
            app.fire(0, click("Close")).await;
        }
        app.settle(added).await;
        let answer = app.settle(pressed).await;
        refused(&app, &answer, ReasonClass::Evidence, "an older page");
        // The page goes on, and names the row by its identifier.
        app.fire(1, click("Mark")).await;
        let shown = texts(app.view(1), "p");
        assert!(shown[0].ends_with(":struck"), "{list:?}: {shown:?}");
        app.shutdown().await;
    }
}

/// A server that keeps no places stored the answer to the first press.
#[tokio::test]
async fn a_stored_answer_without_places_admits_no_name() {
    let add = format!(r#"put("mine"); {CHOOSE}"#);
    let mut app = Harness::install(compile(&lines("PerSpace", &add)), &[1, 2]).await;
    app.never_waits(1);
    let added = app.submit(1, click("Add"));
    let pressed = app.submit(1, click("Strike"));
    app.lose_reply(&added).await;
    app.edit_receipt(&added, |rows| {
        for row in rows {
            assert!(row.place.take().is_some());
        }
    });
    created(&app.settle(added).await.outcome);
    let answer = app.settle(pressed).await;
    refused(&app, &answer, ReasonClass::Evidence, "an older answer");
    app.fire(1, click("Strike")).await;
    assert_eq!(texts(app.view(1), "p"), ["mine:struck"]);
    app.shutdown().await;
}

/// The first press comes from a page that was open before the edit, and the
/// second one from a page with the edited pattern.
#[tokio::test]
async fn a_press_after_an_edit_reaches_no_other_row() {
    let add = format!(r#"put("first"); put("mine"); {CHOOSE_NEW}"#);
    let source = lines("PerSpace", &add);
    // The first call now creates the row that the page chooses.
    let edited = source.replace(
        r#"put("first"); put("mine");"#,
        r#"put("mine"); put("first");"#,
    );
    for (late, class, shown) in [
        (false, ReasonClass::Evidence, ["first:", "mine:"].as_slice()),
        // The server does not run a press of the older page any more.
        (true, ReasonClass::Dependency, &[]),
    ] {
        let compiled = compile(&source);
        let lock = compiled.updated_lock.clone();
        let app = Harness::install(compiled, &[1, 2]).await;
        let space = installed::id(7);
        // The edit is compared with the saved source.
        let (revision, lock) = socket::save_pattern(app.addr, space, &lock, 1, &source).await;
        let mut app = app.restart(compile(&source), &[1, 2]).await;
        app.never_waits(1);
        let mut added = Some(app.submit(1, click("Add")));
        let event = added.as_ref().and_then(|added| added.event.clone());
        let event = event.unwrap();
        if !late {
            app.settle(added.take().unwrap()).await;
        }
        app.edit(&edited, lock, revision).await;
        // The edit loaded the page again.
        app.never_waits(1);
        if let Some(added) = added {
            app.settle(added).await;
        }
        let predicted = app.submit(1, click("Add")).event.unwrap();
        assert_ne!(predicted.plan, event.plan);
        let mut pressed = app.submit(1, click("Strike"));
        let press = pressed.event.as_mut().unwrap();
        let named = name(&press.session_values, &predicted.client_event_id);
        let id = &event.client_event_id;
        press.session_values[named.start + 4..][..id.len()].copy_from_slice(id);
        press.dependencies = vec![id.clone()];
        let answer = app.settle(pressed).await;
        refused(&app, &answer, class, "an edit");
        assert_eq!(texts(app.view(0), "p"), shown);
        app.shutdown().await;
    }
}

/// The first person alone may read the list and what the handler branches on.
const PRIVATE: &str = r#"
import { type AllowListingSkip, type Confidential, type Default, handler, listWithSkip, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
interface Line { text: string; struck?: string }
interface State {
  secret: Confidential<Default<boolean, false>, Owner>;
  lines: AllowListingSkip<Confidential<Default<Line[], []>, Owner>>;
}
const turn = handler<void, State>((_, s) => { s.secret = !s.secret; });
const add = handler<void, State>((_, s) => {
  const put = () => { s.lines.push({ text: "new" }); };
  if (s.secret) put(); else put();
});
const mark = handler<{ line: Line }, Pick<State, "lines">>(({ line }) => {
  line.struck = "struck";
});
export default pattern((s: PatternState<State>) => {
  const marked = mark(s);
  return { [UI]: <main>
    <button onClick={turn(s)}>Turn</button><button onClick={add(s)}>Add</button>
    {listWithSkip(s.lines).map((line) => <div>
      <p>{line.text}:{line.struck}</p><button onClick={() => marked({ line })}>Mark</button>
    </div>)}
  </main> };
});"#;

/// Sends an event without a page, and returns the outcome.
async fn send(socket: &mut socket::Socket, event: EventMessage) -> Outcome {
    let id = event.client_event_id.clone();
    let message = ClientMessage::Event(event).encode().unwrap();
    socket.send(Message::Binary(message.into())).await.unwrap();
    loop {
        let ServerMessage::Frame(frame) = socket::receive(socket).await else {
            panic!("Expected an outcome")
        };
        let mut outcomes = frame.outcomes.into_iter();
        if let Some(outcome) = outcomes.find(|outcome| outcome.client_event_id == id) {
            return outcome.kind;
        }
    }
}

/// The place of a row follows from what its handler branched on. No answer
/// depends on it for a person who may not read that.
#[tokio::test]
async fn a_name_does_not_tell_which_branch_ran() {
    let source = PRIVATE.replace("OWNER", socket::key(1).did().as_ref());
    let mut app = Harness::everyone_writes(compile(&source), &[1]).await;
    let mut names = vec![];
    let mut row = [0; 32];
    let mut add = None;
    for turn in [false, true] {
        if turn {
            app.fire(0, click("Turn")).await;
        }
        let added = app.fire(0, click("Add")).await;
        // The answer to a person who may read the condition states no place.
        row = created(&added.outcome);
        app.edit_receipt(&added.submission, |rows| {
            let number = Place::join(rows[0].place, rows[0].ordinal).to_le_bytes();
            names.push([rows[0].site.as_slice(), &number].concat());
        });
        add = added.submission.event;
    }
    assert_eq!(names[0][..32], names[1][..32]);
    assert_ne!(names[0], names[1]);
    let add = add.unwrap();
    let mark = app.submit(0, click("Mark").nth(1));
    let mark = app.settle(mark).await.submission.event.unwrap();
    let mut other = socket::authenticate(app.addr, 7, 2).await;
    let mut next = 0;
    let mut with_id = |event: &EventMessage| {
        next += 1;
        EventMessage {
            client_event_id: vec![next; 32],
            ..event.clone()
        }
    };
    for _ in 0..2 {
        for name in &names {
            let added = with_id(&add);
            let mut pressed = with_id(&mark);
            let event = added.client_event_id.clone();
            let length = (event.len() as u32).to_le_bytes();
            let name = [length.as_slice(), &event, name].concat();
            on_new_row(&mut pressed, &row, &event, &name);
            let answer = send(&mut other, added).await;
            let Outcome::Receipt(answer) = answer else {
                panic!("{answer:?}")
            };
            assert_eq!(answer.disposition, Disposition::Undisclosed);
            let reason = Reason::new(ReasonClass::Dependency);
            let answer = send(&mut other, pressed).await;
            assert_eq!(answer, Outcome::Refused { reason });
        }
        app.fire(0, click("Turn")).await;
    }
    // The other person's presses are not admitted, so they create no row.
    assert_eq!(texts(app.view(0), "p"), ["new:", "new:struck"]);
    app.shutdown().await;
}

const CLOCK: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Line { name: string; at: number }
interface State { draft: PerSession<Default<string, "">>; start: Default<number, 0>; lines: Default<Line[], []> }
const start = handler<void, State>((_, s, ctx) => {
  s.draft = "typed";
  s.start = ctx.time * 1000;
  s.lines.push({name: "marker", at: s.start - 1000});
});
const add = handler<void, State>((_, s) => {
  const now = Date.now();
  s.lines.push({name: "note", at: now});
  GUARD
});
const edit = handler<{line: Line}, State>(({line}) => { line.name = "edited"; });
export default pattern((s: PatternState<State>) => {
  const rename = edit(s);
  return { [UI]: <main>
    <button onClick={start(s)}>Start</button><button onClick={add(s)}>Add</button>
    <i>{s.start}</i>
    {s.lines.toSorted((a,b) => a.at - b.at).map(line =>
      <div><p>{line.name}</p><b>{line.at}</b><button onClick={() => rename({line})}>Edit</button></div>)}
  </main> };
});"#;

async fn slow_clock(guard: &str) -> (Harness, u64) {
    let mut app = Harness::install(compile(&CLOCK.replace("GUARD", guard)), &[1]).await;
    app.fire(0, click("Start")).await;
    let start = app.view(0).one("i").text.parse::<u64>().unwrap();
    (app, start - 3000)
}

#[tokio::test]
async fn server_time_reorders_a_new_row_and_keeps_the_following_edit() {
    let (mut app, now) = slow_clock("").await;
    let add = app.submit_at(0, click("Add"), now as f64 + 123.);
    assert_eq!(texts(&add.predicted, "p"), ["note", "marker"]);
    assert_eq!(texts(&add.predicted, "b")[0], now.to_string());
    let edit = app.submit(0, click("Edit").nth(0));
    assert_eq!(texts(&edit.predicted, "p"), ["edited", "marker"]);
    assert_eq!(texts(&edit.predicted, "b")[0], now.to_string());
    assert!(matches!(
        app.settle(add).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    let rows = texts(app.view(0), "p");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], "marker");
    assert!(matches!(rows[1].as_str(), "note" | "edited"));
    assert!(matches!(
        app.settle(edit).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(texts(app.view(0), "p"), ["marker", "edited"]);
    assert!(texts(app.view(0), "b")[1].parse::<u64>().unwrap() >= now + 3000);
    app.reload(0).await;
    assert_eq!(texts(app.view(0), "p"), ["marker", "edited"]);
    app.shutdown().await;
}

#[tokio::test]
async fn the_server_decides_a_throw_after_a_clock_read() {
    use commonfabric_core_store::schema::outcome::Detail;
    let (mut app, now) = slow_clock(
        r#"if (now < s.start) throw new Error("Too early");
        s.lines.push({name: s.draft, at: now + 1000});"#,
    )
    .await;
    let add = app.submit_at(0, click("Add"), now as f64);
    assert!(!add.predicted.refused);
    assert_eq!(texts(&add.predicted, "p"), ["marker"]);
    assert!(matches!(
        app.settle(add).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(texts(app.view(0), "p"), ["marker", "note", "typed"]);
    app.shutdown().await;

    let (mut app, now) = slow_clock(r#"if (now >= s.start) throw new Error("Too late");"#).await;
    let add = app.submit_at(0, click("Add"), now as f64);
    assert_eq!(texts(&add.predicted, "p"), ["note", "marker"]);
    let Some(Outcome::Refused { reason }) = app.settle(add).await.outcome else {
        panic!()
    };
    assert_eq!(
        reason.detail(),
        Some(&Detail::Handler("Too late".encode_utf16().collect()))
    );
    assert!(app.view(0).refused);
    assert_eq!(texts(app.view(0), "p"), ["marker"]);
    app.shutdown().await;
}

/// The unvisited clock read cannot change the result of this press.
#[tokio::test]
async fn a_throw_before_the_clock_read_stays_local() {
    let source = CLOCK.replace("GUARD", "").replace(
        "const now = Date.now();",
        r#"if (s.start === 0) throw new Error("Start first");
        const now = Date.now();"#,
    );
    let mut app = Harness::install(compile(&source), &[1]).await;
    let add = app.submit(0, click("Add"));
    assert!(add.event.is_none());
    assert!(add.predicted.refused);
    assert!(texts(&add.predicted, "p").is_empty());
    app.shutdown().await;
}

/// The page can show a row of a long list without holding it. An edit that needs
/// the row before the clock and the draft must still send the draft.
#[tokio::test]
async fn a_missing_row_before_the_clock_read_still_sends_the_draft() {
    let marker = r#"s.lines.push({name: "marker", at: s.start - 1000});"#;
    let more = r#"for (let i = 0; i < 50; i++) s.lines.push({name: "more", at: s.start});"#;
    let source = CLOCK
        .replace("GUARD", "")
        .replace(marker, &[marker, more].concat())
        .replace(
            r#"handler<{line: Line}, State>(({line}) => { line.name = "edited";"#,
            "handler<{line: Line}, State>(({line}, s) => { line.name = line.name + s.draft; line.at = Date.now() - 5000;",
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Start")).await;
    let edit = app.submit(0, click("Edit").nth(0));
    assert_eq!(texts(&edit.predicted, "p")[0], "marker");
    assert!(matches!(
        app.settle(edit).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(texts(app.view(0), "p")[0], "markertyped");
    app.shutdown().await;
}

/// A tab can put the name of any row into an event. The answer is the same for a
/// row that its person may not know of and for one that is not there. A new
/// connection takes no name of a row from the tab (CLIENT-7).
#[tokio::test]
async fn an_answer_does_not_tell_whether_a_named_row_exists() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Row { name: string }
interface State {
  rows: PerUser<Default<Row[], []>>;
  report: Default<string, "">;
  chosen?: PerSession<Row>;
  also?: PerSession<Row>;
}
const add = handler<void, State>((_, s) => { s.rows.push({ name: "row" }); });
const choose = handler<void, State>((_, s) => {
  const row = s.rows.at(0);
  s.chosen = row;
  s.also = row;
});
const report = handler<void, State>((_, s) => {
  s.report = s.chosen === undefined ? "none" : s.also === undefined ? "one" : "both";
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={choose(s)}>Choose</button>
  <button onClick={report(s)}>Report</button><p>{s.report}</p>
  <b>{s.chosen === undefined ? "none" : s.also === undefined ? "one" : "both"}</b>
</main> }));"#;
    let compiled = compile(source);
    let name = format!("{}.rows", compiled.root);
    let list = compiled.updated_lock.relations.active[&name].to_le_bytes();
    let mut app = Harness::install(compiled, &[1, 2]).await;
    let hidden = created(&app.fire(0, click("Add")).await.outcome);
    let own = created(&app.fire(1, click("Add")).await.outcome);
    app.fire(1, click("Choose")).await;
    // Puts two other rows in the places of the one that the tab chose.
    let row = |id: [u8; 32]| [&list[..], &id[..]].concat();
    let naming = |mut values: Vec<u8>, rows: [[u8; 32]; 2]| {
        let own = row(own);
        let places = values.windows(own.len()).enumerate();
        let places = places.filter_map(|(at, part)| (part == own).then_some(at));
        let places: Vec<_> = places.collect();
        assert_eq!(places.len(), 2);
        for (at, id) in places.into_iter().zip(rows) {
            values[at..at + own.len()].copy_from_slice(&row(id));
        }
        values
    };
    // A run of 32 identical bytes can also match a window one byte
    // earlier or later when the adjacent byte happens to match.
    let absent_id = |start: u8| std::array::from_fn(|i| start + i as u8);
    let (never, other) = (absent_id(32), absent_id(64));
    // What the page gets: its size, and how often it names each row.
    let told = |message: &ServerMessage, rows: [[u8; 32]; 2]| {
        let bytes = message.encode().unwrap();
        let times = |id: [u8; 32]| bytes.windows(32).filter(|part| *part == id).count();
        (bytes.len(), rows.map(times))
    };
    // Each pair differs from the one before it, so each answer names its rows.
    let absent = [
        [other, never],
        [hidden, never],
        [other, hidden],
        [never, other],
    ];
    let mut answers = vec![];
    let mut sent = vec![];
    // The first press changes the report, so its answer has another size.
    for rows in std::iter::once([never, absent_id(96)]).chain(absent) {
        let mut press = app.submit(1, click("Report"));
        let values = &mut press.event.as_mut().unwrap().session_values;
        *values = naming(std::mem::take(values), rows);
        sent.push(values.clone());
        let done = app.settle(press).await;
        let committed = matches!(done.outcome, Some(Outcome::Committed { .. }));
        let answer = told(&ServerMessage::Frame(done.answer.unwrap()), rows);
        answers.push((committed, answer, app.view(0).one("p").text.clone()));
    }
    answers.remove(0);
    sent.remove(0);
    assert!(!answers[0].1.1.contains(&0), "{answers:?}");
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{answers:?}"
    );
    assert_eq!(app.view(0).one("p").text, "none");

    let mut pages = vec![];
    for (values, rows) in sent.into_iter().zip(absent) {
        let page = app.reconnect_stating(1, values).await;
        pages.push(told(&page, rows));
    }
    assert_eq!(pages[0].1, [0, 0], "{pages:?}");
    assert!(pages.iter().all(|page| *page == pages[0]), "{pages:?}");

    // The page still has the row that it chose, and says so with its own values.
    app.reconnect(1).await;
    assert_eq!(app.view(1).one("b").text, "both");
    app.fire(1, click("Report")).await;
    assert_eq!(app.view(0).one("p").text, "both");
    app.shutdown().await;
}

const TASKS: &str = r#"
import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
interface Line { title: string; done: boolean }
interface State { lines: Default<Line[], []>; total: Default<number, 42> }
const add = handler<void, State>((_, s) => {
  s.lines.push({title:"milk", done:true});
  s.lines.push({title:"rice", done:false});
});
const count = handler<void, State>((_, s) => {
  s.total = 99;
  s.total = s.lines.length;
});
const finish = handler<void, State>((_, s) => {
  for (const line of s.lines.filter(l => l.title === "rice")) line.done = true;
});
const clear = handler<void, State>((_, s) => {
  for (const line of s.lines.filter(l => l.done)) s.lines.remove(line);
});
export default pattern((s: PatternState<State>) => ({[UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={count(s)}>Count</button>
  <button onClick={finish(s)}>Finish</button>
  <button onClick={clear(s)}>Clear completed</button>
  <b>{s.total}</b>
  {s.lines.map(line => <p>{line.title}{line.done ? " done" : ""}</p>)}
</main>}));"#;

/// A second press sees the rows that the first press has left, before
/// either answer. A seek sees the same complete list as a scan.
#[tokio::test]
async fn a_page_counts_and_edits_a_complete_list_before_the_answer() {
    let mut app = Harness::install(compile(TASKS), &[1]).await;
    let empty = app.submit(0, click("Count"));
    assert_eq!(empty.predicted.one("b").text, "0");
    app.settle(empty).await;
    app.fire(0, click("Add")).await;
    let clear = app.submit(0, click("Clear completed"));
    assert_eq!(texts(&clear.predicted, "p"), ["rice"]);
    let count = app.submit(0, click("Count"));
    assert_eq!(count.predicted.one("b").text, "1");
    app.settle(clear).await;
    app.settle(count).await;
    let finish = app.submit(0, click("Finish"));
    assert_eq!(texts(&finish.predicted, "p"), ["rice done"]);
    app.settle(finish).await;
    app.reload(0).await;
    assert_eq!(texts(app.view(0), "p"), ["rice done"]);
    assert_eq!(app.view(0).one("b").text, "1");
    app.shutdown().await;
}

/// The count must wait once a finished view replaces the rows. The write
/// before the scan does not appear either.
#[tokio::test]
async fn a_page_stops_counting_when_the_list_outgrows_its_hold() {
    let source = TASKS.replace(
        r#"s.lines.push({title:"rice", done:false});"#,
        r#"for (let i = 0; i < 50; i++) s.lines.push({title:"rice", done:false});"#,
    );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Add")).await;
    assert_eq!(texts(app.view(0), "p").len(), 51);
    let count = app.submit(0, click("Count"));
    assert!(count.event.is_some());
    assert_eq!(count.predicted.one("b").text, "42");
    app.settle(count).await;
    assert_eq!(app.view(0).one("b").text, "51");
    let finish = app.submit(0, click("Finish"));
    assert_eq!(texts(&finish.predicted, "p")[1], "rice");
    app.settle(finish).await;
    assert_eq!(texts(app.view(0), "p")[1], "rice done");
    app.shutdown().await;
}

/// The server takes back the rows of the long list alone.
#[tokio::test]
async fn a_list_that_outgrows_its_hold_leaves_the_other_lists_in_the_browser() {
    let source = TASKS
        .replace(
            "interface State {",
            "interface State { notes: Default<{ text: string }[], []>;",
        )
        .replace(
            "const count =",
            r#"const note = handler<void, State>((_, s) => { s.notes.push({ text: "note" }); });
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 51; i++) s.lines.push({ title: "filler", done: false });
});
const count ="#,
        )
        .replace(
            "</main>",
            r#"<button onClick={note(s)}>Note</button>
  <button onClick={fill(s)}>Fill</button>
  {s.notes.map(note => <i>{note.text}</i>)}</main>"#,
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Fill")).await;
    assert_eq!(texts(app.view(0), "p").len(), 51);
    let note = app.submit(0, click("Note"));
    assert_eq!(texts(&note.predicted, "i"), ["note"]);
    app.settle(note).await;
    assert_eq!(texts(app.view(0), "i"), ["note"]);
    app.shutdown().await;
}

/// A list and a total beside a link show each change at once, also if the link
/// does not open.
#[tokio::test]
async fn a_list_beside_a_link_changes_before_the_answer() {
    for address in ["https://example.com/", "javascript:forbidden"] {
        let source = TASKS
            .replace(
                "interface State {",
                &format!("interface State {{ address: Default<string, \"{address}\">;"),
            )
            .replace(
                "<b>{s.total}</b>",
                "<b>{s.total}</b><a href={s.address}>Open</a>",
            );
        let mut app = Harness::install(compile(&source), &[1]).await;
        let links = texts(app.view(0), "a").len();
        app.fire(0, click("Add")).await;
        assert_eq!(texts(app.view(0), "p"), ["milk done", "rice"]);
        let finish = app.submit(0, click("Finish"));
        assert_eq!(texts(&finish.predicted, "p"), ["milk done", "rice done"]);
        let count = app.submit(0, click("Count"));
        assert_eq!(count.predicted.one("b").text, "2");
        assert_eq!(texts(&count.predicted, "a").len(), links);
        app.settle(finish).await;
        app.settle(count).await;
        assert_eq!(app.view(0).one("b").text, "2");
        assert_eq!(texts(app.view(0), "a").len(), links);
        app.reload(0).await;
        assert_eq!(texts(app.view(0), "p"), ["milk done", "rice done"]);
        app.shutdown().await;
    }
}

/// The part of the page that a person signs shows only what the server has
/// confirmed, also where it draws the same rows as a list beside it.
#[tokio::test]
async fn a_list_beside_a_reviewed_control_changes_before_the_answer() {
    let source = TASKS
        .replace("type Default,", "type Default, type TrustedActionWrite,")
        .replace(
            "interface State {",
            r#"interface State {
  sent: TrustedActionWrite<Default<string, "">, typeof send, "Send", "Card">;"#,
        )
        .replace(
            "const clear =",
            r#"const send = handler<void, State>((_, s) => { s.sent = "all"; });
const clear ="#,
        )
        .replace(
            "</main>",
            r#"{s.total === 42 ? <section data-ui-pattern="Card" data-ui-event-integrity="Card">
    {s.lines.map(line => <i>{line.title}{line.done ? " done" : ""}</i>)}
    <button data-ui-action="Send" onClick={send(s)}>Send</button>
  </section> : null}<em>{s.sent}</em></main>"#,
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Add")).await;
    let finish = app.submit(0, click("Finish"));
    assert_eq!(texts(&finish.predicted, "p"), ["milk done", "rice done"]);
    assert_eq!(texts(&finish.predicted, "i"), ["milk done", "rice"]);
    app.settle(finish).await;
    assert_eq!(texts(app.view(0), "i"), ["milk done", "rice done"]);
    app.shutdown().await;
}

/// A list can grow between the two executions. The server needs the draft
/// from the press even though the page did not reach the read.
#[tokio::test]
async fn a_count_that_changes_before_the_commit_keeps_the_draft() {
    let source = TASKS
        .replace("type Default,", "type Default, type PerSession,")
        .replace(
            "interface State {",
            "interface State { draft: PerSession<Default<number, 0>>;",
        )
        .replace(
            "const count =",
            "const typeDraft = handler<void, State>((_, s) => { s.draft = 7; }); const count =",
        )
        .replace(
            "<main>",
            "<main><button onClick={typeDraft(s)}>Type</button>",
        )
        .replace(
            "s.total = s.lines.length;",
            "if (s.lines.length > 0) s.total = s.draft;",
        );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, click("Type")).await;
    let count = app.submit(0, click("Count"));
    assert_eq!(count.predicted.one("b").text, "99");
    app.fire(1, click("Add")).await;
    assert!(matches!(
        app.settle(count).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(0).one("b").text, "7");
    app.shutdown().await;
}
