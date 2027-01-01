//! Presses that use stored values which no view of the page shows, or a choice
//! of the tab beside stored values.

use super::{given_inputs::Made, *};

/// `VIEW` shows the state, and `NOTE` is the type of a text in it.
const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface State {
  names: Default<string[], []>; step: Default<number, 1>; note: NOTE;
  count: PerSession<Default<number, 0>>; chosen: PerSession<Default<boolean, false>>;
}
const more = handler<void, State>((_, s) => { s.step = s.step + 1; });
const count = handler<void, State>((_, s) => { s.count = s.count + s.step; });
const write = handler<void, State>((_, s) => { s.note = "a secret"; });
const pick = handler<void, State>((_, s) => { s.chosen = !s.chosen; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={more(s)}>More</button><button onClick={count(s)}>Count</button>
  <button onClick={write(s)}>Write</button><button onClick={pick(s)}>Pick</button>
  VIEW
</main> }));"#;

/// The page shows a list and what this tab counted. It does not show the step.
const COUNT: &str = "{s.names.map((name) => <p>{name}</p>)}<b>{s.count}</b>";

/// The tab chooses whether the page shows the step.
const CHOICE: &str = "<b>{s.chosen ? s.step : 0}</b>";

const PUBLIC: &str = "Default<string, \"\">";

/// Only the first person may read the text.
const PRIVATE: &str = "Confidential<Default<string, \"\">, Owner>";

/// Makes an instance whose page two people have open. The type of its text is
/// `note`.
async fn open(view: &str, note: &str) -> Made {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let page = PAGE
        .replace("VIEW", view)
        .replace("NOTE", note)
        .replace("OWNER", &owner);
    Made::of(&page, &[]).await
}

fn shown(made: &Made, person: usize) -> String {
    made.app.view(person).one("b").text.clone()
}

#[tokio::test]
async fn a_press_uses_at_once_a_stored_value_that_the_page_does_not_show() {
    let mut made = open(COUNT, PUBLIC).await;
    assert_eq!(made.press(0, "Count").await, ["1", "1"]);
    made.press(1, "More").await;
    assert_eq!(made.press(0, "Count").await, ["3", "3"]);
    made.app.shutdown().await;
}

/// The text and the step are in one stored row, which the second person gets
/// whole or not at all.
#[tokio::test]
async fn a_press_waits_if_its_values_are_beside_one_that_the_person_may_not_read() {
    let mut made = open(COUNT, PRIVATE).await;
    made.press(0, "Write").await;
    assert_eq!(made.press(0, "Count").await, ["1", "1"]);
    assert_eq!(made.press(1, "Count").await, ["0", "1"]);
    assert!(made.app.received(0, "a secret") && !made.app.received(1, "a secret"));
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_choice_of_the_tab_shows_at_once_the_stored_value_that_it_selects() {
    let mut made = open(CHOICE, PUBLIC).await;
    assert_eq!(made.press(0, "Pick").await, ["1", "1"]);
    made.press(1, "More").await;
    assert_eq!(shown(&made, 0), "2");
    assert_eq!(made.press(0, "Pick").await, ["0", "0"]);
    made.app.shutdown().await;
}

/// The server draws the page from when its row has a text that the person may
/// not read.
#[tokio::test]
async fn a_page_that_loses_its_row_keeps_the_choice_of_the_tab() {
    for reconnects in [false, true] {
        let mut made = open(CHOICE, PRIVATE).await;
        made.press(1, "Pick").await;
        if reconnects {
            made.app.disconnect(1).await;
            made.app.reconnect(1).await;
        }
        made.press(0, "Write").await;
        made.press(0, "More").await;
        assert_eq!(shown(&made, 1), "2", "{reconnects}");
        assert_eq!(made.press(1, "Pick").await[1], "0", "{reconnects}");
        assert!(!made.app.received(1, "a secret"));
        made.app.shutdown().await;
    }
}

/// Such a page would not tell the server what the tab chose.
#[tokio::test]
async fn a_page_that_does_not_learn_what_it_computes_waits_for_a_choice() {
    let mut made = open(CHOICE, PUBLIC).await;
    made.app.reopen_older().await;
    assert_eq!(made.press(0, "Pick").await, ["0", "1"]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_page_that_does_not_learn_what_it_computes_gets_no_row_for_a_handler() {
    for (older, shown) in [(false, "1"), (true, "0")] {
        let mut made = open(COUNT, PUBLIC).await;
        if older {
            made.app.reopen_older().await;
        }
        made.press(1, "Write").await;
        assert_eq!(made.app.received(0, "a secret"), !older);
        assert_eq!(made.press(0, "Count").await, [shown, "1"]);
        made.app.shutdown().await;
    }
}

/// The handler reads a row that the state refers to, and the second person may
/// not read all of that row.
#[tokio::test]
async fn a_press_waits_while_its_values_refer_to_a_row_that_the_person_may_not_read() {
    const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface Size { value: number; note: Confidential<string, Owner> }
interface State {
  sizes: Default<Size[], []>; size?: Size; count: PerSession<Default<number, 0>>;
}
const add = handler<void, State>((_, s) => { s.sizes.push({ value: 7, note: "a secret" }); });
const keep = handler<void, State>((_, s) => { s.size = s.sizes.at(0); });
const count = handler<void, State>((_, s) => { s.count = s.count + (s.size?.value ?? 1); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={keep(s)}>Keep</button>
  <button onClick={count(s)}>Count</button><b>{s.count}</b>
</main> }));"#;
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let mut made = Made::of(&PAGE.replace("OWNER", &owner), &[]).await;
    assert_eq!(made.press(1, "Count").await, ["1", "1"]);
    made.press(0, "Add").await;
    made.press(0, "Keep").await;
    assert_eq!(made.press(0, "Count").await, ["7", "7"]);
    for (before, after) in [("1", "8"), ("8", "15")] {
        assert_eq!(made.press(1, "Count").await, [before, after]);
    }
    assert!(!made.app.received(1, "a secret"));
    made.app.shutdown().await;
}

/// The cover makes the server draw the view, which also shows the draft. The
/// handler reads a stored value before it keeps the draft.
#[tokio::test]
async fn a_view_that_the_server_draws_shows_at_once_what_a_press_keeps_in_the_tab() {
    const PAGE: &str = r#"
import {
  type BlobRef, type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
interface State {
  open: Default<boolean, true>; cover?: BlobRef; draft: PerSession<Default<string, "">>;
}
const edit = handler<{ value: string }, State>(({ value }, s) => {
  if (!s.open) throw new Error("closed");
  s.draft = value;
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  {s.cover !== undefined && <img src={s.cover} alt="" />}
  <cf-input value={s.draft} oncf-input={edit(s)} /><b>{s.draft}</b>
</main> }));"#;
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    for draft in ["Tea", "Tea and", ""] {
        let edit = on("cf-input", "cf-input", json!({ "value": draft }));
        let edit = app.submit(0, edit);
        assert_eq!(edit.predicted.one("cf-input").value, draft);
        assert_eq!(edit.predicted.one("b").text, draft);
        app.settle(edit).await;
        assert_eq!(app.view(0).one("cf-input").value, draft);
        assert_eq!(app.view(0).one("b").text, draft);
    }
    app.shutdown().await;
}
