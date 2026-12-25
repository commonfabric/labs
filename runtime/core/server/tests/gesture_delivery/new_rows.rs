//! Presses on a row that an earlier press of the same person creates, made
//! before the answer to that press is there.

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

/// Whether another person closes the list before the first press arrives.
#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Kept,
    Closed,
}

/// Presses Add and then Strike without waiting, and settles both.
async fn press_twice(scope: &str, add: &str, list: List) -> (Harness, Delivery) {
    let mut app = Harness::install(compile(&lines(scope, add)), &[1, 2]).await;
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
import { type Confidential, type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI, type Verb } from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
interface Line { text: string; about?: Line; secret?: Confidential<string, Owner> }
interface Mark { line: Line }
interface State {
  open: Default<boolean, true>;
  lines: PerSpace<Default<Line[], []>>;
  chosen?: PerSession<Line>;
  picked: PerSession<Default<Line | null, null>>;
  marks: PerSession<Default<Mark[], []>>;
  draft: PerSession<Default<string, "typed">>;
  mode?: PerSession<string>;
}
const close = handler<void, State>((_, s) => { s.open = false; });
const rename = handler<void, State>((_, s) => { for (const line of s.lines) line.text = line.text + "!"; });
const first = handler<void, State>((_, s) => { s.lines.push({ text: "first" }); s.chosen = s.lines.at(-1); });
const add = handler<void, State>((_, s) => { ADD });
const strike = handler<void, State>((_, s) => { for (const mark of s.marks) mark.line.text = mark.line.text + " struck"; });
const Bar = pattern((s: PatternState<{ press: Verb<void> }>) => ({
  [UI]: <nav><button onClick={s.press}>Child</button></nav>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button><button onClick={close(s)}>Close</button>
    <button onClick={rename(s)}>Rename</button><button onClick={first(s)}>First</button>
    <button onClick={strike(s)}>Strike</button><Bar press={add(s)} />
    <i>{s.open ? "open" : "closed"}</i>{s.lines.map((line) => <p>{line.text}</p>)}
    <b>{s.chosen?.text ?? "none"}</b><em>{s.picked?.text ?? "none"}</em>
    <q>{s.mode ?? "view"}</q><u>{s.draft}</u>
    <ul>{s.marks.map((mark) => <li>{mark.line.text}</li>)}</ul>
  </main>,
}));"#;

fn choices(add: &str) -> CompiledPlan {
    let owner = socket::key(1).did().to_string();
    compile(&CHOICES.replace("OWNER", &owner).replace("ADD", add))
}

/// Chooses the last row in each way in which a tab can hold one.
const HOLD: &str = r#"
  const line = s.lines.at(-1);
  if (line !== undefined) { s.chosen = line; s.picked = line; s.marks.push({ line }); }
  s.mode = "edit"; s.draft = "";"#;

/// The chosen row, the picked one, the marked ones, the mode and the draft.
fn held(view: &View) -> [String; 5] {
    let one = |tag| view.one(tag).text.clone();
    [
        one("b"),
        one("em"),
        texts(view, "li").join(","),
        one("q"),
        one("u"),
    ]
}

/// Loses the answer to a press on `button` that creates rows, lets another
/// person press `other`, and gives what the tab holds once the stored answer
/// has come.
async fn held_after(
    plan: CompiledPlan,
    button: &str,
    earlier: bool,
    other: Option<(&str, &str)>,
) -> [String; 5] {
    let mut app = Harness::install(plan, &[1, 2]).await;
    if earlier {
        app.fire(1, click("First")).await;
        assert_eq!(app.view(1).one("b").text, "first");
    }
    let added = app.submit(1, click(button));
    app.lose_reply(&added).await;
    if let Some((button, shown)) = other {
        app.fire(0, click(button)).await;
        app.shows(1, shown).await;
    }
    let answer = app.settle(added).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    let held = held(app.view(1));
    app.shutdown().await;
    held
}

/// Every way of holding a row forgets it. The other values of the press stay,
/// and the row from before the press does not come back beside them. After a
/// press in a pattern within the page, the stored answer has no row to compare.
#[tokio::test]
async fn a_tab_forgets_a_new_row_that_it_cannot_find_again() {
    let add = format!(
        r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") s.lines.push({{ text }}); {HOLD}"#
    );
    for earlier in [false, true] {
        let close = Some(("Close", "closed"));
        let kept = held_after(choices(&add), "Add", earlier, None).await;
        assert_eq!(kept, ["mine", "mine", "mine", "edit", ""], "{earlier}");
        for (button, other) in [("Add", close), ("Child", None), ("Child", close)] {
            let lost = held_after(choices(&add), button, earlier, other).await;
            let name = format!("{earlier} {button} {other:?}");
            assert_eq!(lost, ["none", "none", "", "edit", ""], "{name}");
        }
    }
}

/// A field that needs a row keeps the one from before the press. The tab shows
/// that row, so the next press changes the row that the person sees.
#[tokio::test]
async fn a_field_that_needs_a_row_keeps_the_one_that_the_tab_shows() {
    let add = r#"const mark = s.marks.at(0);
  if (mark === undefined) {
    s.lines.push({ text: "first" });
    const line = s.lines.at(-1);
    if (line !== undefined) s.marks.push({ line });
  } else {
    for (const text of ["other", "mine"]) if (s.open || text !== "other") s.lines.push({ text });
    const line = s.lines.at(-1);
    if (line !== undefined) mark.line = line;
  }"#;
    for (close, held, lines) in [
        (false, "mine struck", ["first", "other", "mine struck"]),
        (true, "first struck", ["first struck", "other", "mine"]),
    ] {
        let mut app = Harness::install(choices(add), &[1, 2]).await;
        app.fire(1, click("Add")).await;
        let added = app.submit(1, click("Add"));
        app.lose_reply(&added).await;
        if close {
            app.fire(0, click("Close")).await;
            app.shows(1, "closed").await;
        }
        app.settle(added).await;
        let shown = held.trim_end_matches(" struck");
        assert_eq!(texts(app.view(1), "li"), [shown]);
        app.fire(1, click("Strike")).await;
        assert_eq!(texts(app.view(1), "li"), [held]);
        assert_eq!(texts(app.view(1), "p"), lines);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_tab_forgets_a_new_row_that_somebody_changed_before_the_answer() {
    let add = format!(r#"s.lines.push({{ text: "mine" }}); {HOLD}"#);
    let held = held_after(choices(&add), "Add", false, Some(("Rename", "mine!"))).await;
    assert_eq!(held, ["none", "none", "", "edit", ""]);
}

/// The rows look alike, and what they refer to tells them apart.
#[tokio::test]
async fn a_tab_compares_the_rows_that_new_rows_refer_to() {
    let add = format!(
        r#"const all = s.lines.slice(0, 2);
  for (const about of all) if (s.open || about.text !== "a") s.lines.push({{ text: "note", about }});
  if (all.length === 0) {{ s.lines.push({{ text: "a" }}); s.lines.push({{ text: "b" }}); }}
  else {{ {HOLD} }}"#
    );
    for (other, chosen) in [(None, "note"), (Some(("Close", "closed")), "none")] {
        let mut app = Harness::install(choices(&add), &[1, 2]).await;
        app.fire(1, click("Add")).await;
        let added = app.submit(1, click("Add"));
        app.lose_reply(&added).await;
        if let Some((button, shown)) = other {
            app.fire(0, click(button)).await;
            app.shows(1, shown).await;
        }
        app.settle(added).await;
        assert_eq!(app.view(1).one("b").text, chosen);
        app.shutdown().await;
    }
}

/// The page does not get a row with a field that its reader may not see.
#[tokio::test]
async fn a_tab_forgets_new_rows_that_differ_in_a_withheld_field() {
    let add = format!(
        r#"for (const secret of ["a", "b"]) if (s.open || secret !== "a") s.lines.push({{ text: "same", secret }}); {HOLD}"#
    );
    let held = held_after(choices(&add), "Add", false, Some(("Close", "closed"))).await;
    assert_eq!(held, ["none", "none", "", "edit", ""]);
}

/// An ordinary press, from the page itself and from a pattern within it.
#[tokio::test]
async fn a_tab_keeps_the_new_row_that_an_ordinary_press_chose() {
    let add = format!(r#"s.lines.push({{ text: "mine" }}); {HOLD}"#);
    let mut app = Harness::install(choices(&add), &[1, 2]).await;
    for button in ["Add", "Child"] {
        app.fire(1, click(button)).await;
        let held = held(app.view(1));
        assert_eq!(held[0], "mine", "{button}");
        assert_eq!(held[1], "mine", "{button}");
        assert_eq!(held[3..], ["edit", ""], "{button}");
    }
    assert_eq!(texts(app.view(1), "li"), ["mine", "mine"]);
    app.shutdown().await;
}

/// The second press waits for the answer that the connection lost.
#[tokio::test]
async fn a_waiting_press_strikes_no_row_that_it_did_not_choose() {
    let looped =
        r#"for (const text of ["other", "mine"]) if (s.open || text !== "other") put(text);"#;
    let skipped = r#"if (s.open) put("other"); put("mine");"#;
    for add in [looped, skipped] {
        let source = lines("PerSpace", &format!("{add} {CHOOSE}"));
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        let added = app.submit(1, click("Add"));
        let pressed = app.submit(1, click("Strike"));
        app.lose_reply(&added).await;
        app.shows(0, "other:").await;
        app.fire(0, click("Close")).await;
        app.settle(added).await;
        let other = |app: &Harness| texts(app.view(1), "p").first().cloned();
        assert_eq!(other(&app).as_deref(), Some("other:"), "{add}");
        let answer = app.settle(pressed).await;
        assert_eq!(other(&app).as_deref(), Some("other:"), "{add}");
        if add == looped {
            refused(&app, &answer, ReasonClass::Evidence, add);
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn each_press_that_waits_for_a_refused_one_is_refused() {
    let add = format!(r#"if (!s.open) throw new Error("closed"); put("mine"); {CHOOSE}"#);
    let mut app = Harness::install(compile(&lines("PerSpace", &add)), &[1, 2]).await;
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
    let add = format!(r#"if (s.open) {{ put("mine"); {CHOOSE} }} else put("late");"#);
    let source = lines("PerSpace", &add);
    for list in [List::Kept, List::Closed] {
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        let first = created(&app.fire(1, click("Add")).await.outcome);
        let added = app.submit(1, click("Add"));
        let strike = app.submit(1, click("Strike"));
        let mut pressed = app.submit(1, click("Mark"));
        let event = added.event.as_ref().unwrap().client_event_id.clone();
        let bytes = &strike.event.as_ref().unwrap().session_values;
        let name = &bytes[name(bytes, &event)];
        on_new_row(pressed.event.as_mut().unwrap(), &first, &event, name);
        if list == List::Closed {
            app.fire(0, click("Close")).await;
        }
        app.settle(added).await;
        let answer = app.settle(pressed).await;
        if list == List::Kept {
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
    let add = format!(r#"put("first"); put("mine"); {CHOOSE}"#);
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
        let mut added = Some(app.submit(1, click("Add")));
        let event = added.as_ref().and_then(|added| added.event.clone());
        let event = event.unwrap();
        if !late {
            app.settle(added.take().unwrap()).await;
        }
        app.edit(&edited, lock, revision).await;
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
