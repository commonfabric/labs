//! A press releases what it hands to a handler. The browser runs the handler early
//! with the labels that the page has. A refusal of that run does not end the press.

use super::*;
use commonfabric_core_store::schema::outcome::{Detail, ReasonClass};

const PAGE: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler,
  listWithSkip, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface Note { text: string }
interface State {
  closed: Default<boolean, false>;
  title: Default<string, "">;
  shared: Default<{ text: string }[], []>;
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;
}
const write = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
const close = handler<void, State>((_, s) => { s.closed = true; });
const rename = handler<void, State>((_, s) => {
  if (s.title !== "") throw new Error("named");
  s.title = "Buy ";
});
const share = handler<{ text: string }, State>(({ text }, s) => {
  if (s.closed) throw new Error("closed");
  s.shared.push({ text: s.title + text });
});
const read = handler<{ text: string; note: Note }, State>(({ text, note }, s) => {
  s.shared.push({ text });
  s.shared.push({ text: note.text });
});
export default pattern((s: PatternState<State>) => {
  const send = write(s); const shared = share(s); const reads = read(s);
  return { [UI]: <main>
    <button onClick={() => send({ text: "milk" })}>Write</button>
    <button onClick={close(s)}>Close</button>
    <button onClick={rename(s)}>Rename</button>
    {listWithSkip(s.notes).map((note) => <p>{note.text}
      <button onClick={() => shared({ text: note.text })}>Share</button>
      <button onClick={() => reads({ text: note.text, note })}>Read</button>
    </p>)}
    {s.shared.map((entry) => <b>{entry.text}</b>)}
  </main> };
});"#;

/// The button hands over the text of its row, which the page shows.
#[tokio::test]
async fn a_button_shares_the_text_of_a_private_row() {
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    for text in ["Write", "Share"] {
        let outcome = app.fire(0, click(text)).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{text}: {outcome:?}"
        );
    }
    for person in [0, 1] {
        assert_eq!(texts(app.view(person), "b"), ["milk"], "person {person}");
    }
    app.shutdown().await;
}

/// The browser cannot know the answer, because somebody else changed the page.
#[tokio::test]
async fn the_server_refuses_a_press_that_comes_too_late() {
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    app.fire(0, click("Write")).await;
    let shared = app.submit(0, click("Share"));
    assert!(!shared.predicted.refused);
    app.fire(1, click("Close")).await;
    let answer = app.settle(shared).await;
    let Some(Outcome::Refused { reason }) = answer.outcome else {
        panic!("{:?}", answer.outcome)
    };
    assert_eq!(
        reason.detail(),
        Some(&Detail::Handler("closed".encode_utf16().collect()))
    );
    assert!(app.view(0).refused);
    for person in [0, 1] {
        assert!(texts(app.view(person), "b").is_empty(), "person {person}");
    }
    app.shutdown().await;
}

/// The press reads what an earlier press wrote, so it ends with that one.
#[tokio::test]
async fn a_press_ends_with_the_earlier_press_that_it_read() {
    for overtaken in [false, true] {
        let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
        app.fire(0, click("Write")).await;
        let renamed = app.submit(0, click("Rename"));
        let shared = app.submit(0, click("Share"));
        if overtaken {
            app.fire(1, click("Rename")).await;
        }
        app.settle(renamed).await;
        let outcome = app.settle(shared).await.outcome;
        let refused = matches!(&outcome, Some(Outcome::Refused { reason })
            if reason.class() == ReasonClass::Dependency);
        assert_eq!(refused, overtaken, "{outcome:?}");
        let expected: &[&str] = if overtaken { &[] } else { &["Buy milk"] };
        for person in [0, 1] {
            assert_eq!(texts(app.view(person), "b"), expected, "person {person}");
        }
        app.shutdown().await;
    }
}

/// The server gets no private value of the tab, also if the early run read one.
#[tokio::test]
async fn a_press_sends_no_private_value_of_the_tab() {
    let page = PAGE
        .replace(
            "type PatternState, UI",
            "type PatternState, type PerSession, UI",
        )
        .replace(
            "interface State {",
            "interface State {\n  draft: PerSession<Confidential<Default<string, \"\">, Own>>;",
        )
        .replace(
            "const close = handler<void, State>((_, s) => {",
            "const close = handler<void, State>((_, s) => { s.draft = \"secret words\";",
        )
        .replace(
            r#"if (s.closed) throw new Error("closed");"#,
            r#"const same = s.draft === text;"#,
        )
        .replace("s.title + text", "same ? \"\" : text");
    let mut app = Harness::everyone_writes(compile(&page), &[1, 2]).await;
    for text in ["Write", "Close"] {
        app.fire(0, click(text)).await;
    }
    let shared = app.submit(0, click("Share"));
    let event = shared.event.as_ref().unwrap();
    assert!(event.session_values.is_empty());
    app.settle(shared).await;
    app.shutdown().await;
}

/// The server takes the text as supplied by the press, and not what the handler
/// reads from the row.
#[tokio::test]
async fn the_server_refuses_a_handler_that_shares_what_it_read() {
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    app.fire(0, click("Write")).await;
    let answer = app.fire(0, click("Read")).await;
    assert!(
        matches!(answer.outcome, Some(Outcome::Refused { .. })),
        "{:?}",
        answer.outcome
    );
    assert!(app.view(0).refused);
    for person in [0, 1] {
        assert!(texts(app.view(person), "b").is_empty(), "person {person}");
    }
    app.shutdown().await;
}
