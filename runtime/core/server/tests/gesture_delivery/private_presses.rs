//! A press releases what it hands to a handler. The browser runs the handler early
//! with the labels that the page has. A refusal of that run does not end the press.

use super::*;
use commonfabric_core_store::schema::outcome::Detail;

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
  shared: Default<{ text: string }[], []>;
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;
}
const write = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
const close = handler<void, State>((_, s) => { s.closed = true; });
const share = handler<{ text: string }, State>(({ text }, s) => {
  if (s.closed) throw new Error("closed");
  s.shared.push({ text });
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
    {listWithSkip(s.notes).map((note) => <p>
      <button onClick={() => shared({ text: note.text })}>Share</button>
      <button onClick={() => reads({ text: note.text, note })}>Read</button>
    </p>)}
    {s.shared.map((entry) => <b>{entry.text}</b>)}
  </main> };
});"#;

/// The button hands over the text that the page shows.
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

/// The press releases the text that the button shows, and not what the handler reads
/// from the row.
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
