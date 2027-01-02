//! Presses that write values which only some people may read.

use super::{given_inputs::Made, *};

/// `VIEW` shows the state. Only the first person may read the note and the
/// entries. Everyone may read `open`. "Hint" writes there, and what it writes
/// depends on the note if `careful` is set.
const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, type MaxConfidentiality, pattern, type PatternState,
  UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface Entry { text: Confidential<string, Owner> }
interface State {
  note: Confidential<Default<string, "">, Owner>;
  open: MaxConfidentiality<Default<string, "">, readonly []>;
  entries: Confidential<Default<Entry[], []>, Owner>;
  careful: Default<boolean, false>;
}
const write = handler<void, State>((_, s) => { s.note = s.note + "a secret"; });
const add = handler<void, State>((_, s) => { s.entries.push({ text: "a secret" }); });
const care = handler<void, State>((_, s) => { s.careful = true; });
const hint = handler<void, State>((_, s) => {
  if (s.careful) { if (s.note === "") return; }
  s.open = "for everyone";
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={write(s)}>Write</button><button onClick={add(s)}>Add</button>
  <button onClick={care(s)}>Care</button><button onClick={hint(s)}>Hint</button>
  VIEW
</main> }));"#;

/// Makes an instance whose page the given people open.
async fn open(people: &[u8], view: &str) -> Made {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let page = PAGE.replace("VIEW", view).replace("OWNER", &owner);
    Made::shown_to(people, &page, &[]).await
}

#[tokio::test]
async fn a_press_shows_at_once_a_private_value_that_it_writes() {
    let mut made = open(&[1], "<b>{s.note}</b>").await;
    assert_eq!(made.press(0, "Write").await, ["a secret", "a secret"]);
    let twice = "a secreta secret";
    assert_eq!(made.press(0, "Write").await, [twice, twice]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_press_shows_at_once_a_row_that_it_adds_to_a_private_list() {
    let mut made = open(
        &[1],
        "<b>{s.entries.map((entry) => <i>{entry.text}</i>)}</b>",
    )
    .await;
    made.app.submit(0, click("Add"));
    assert_eq!(made.app.view(0).all("i").count(), 1);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_press_shows_at_once_what_it_writes_to_a_field_that_everyone_may_read() {
    let mut made = open(&[1, 2], "<b>{s.open}</b>").await;
    assert_eq!(made.press(0, "Hint").await, ["for everyone"; 2]);
    assert_eq!(made.app.view(1).one("b").text, "for everyone");
    made.app.shutdown().await;
}

/// The text would tell everyone something about the note. The server decides
/// about it, and nothing shows before the answer.
#[tokio::test]
async fn a_press_shows_nothing_if_a_label_refuses_its_write() {
    let mut made = open(&[1, 2], "<b>{s.open}</b>").await;
    made.press(0, "Write").await;
    made.press(0, "Care").await;
    let submitted = made.app.submit(0, click("Hint"));
    assert!(submitted.event.is_some());
    assert_eq!(made.app.view(0).one("b").text, "");
    let answer = made.app.settle(submitted).await;
    let refused = matches!(answer.outcome, Some(Outcome::Refused { .. }));
    assert!(refused, "{:?}", answer.outcome);
    assert_eq!(made.app.view(0).one("b").text, "");
    made.app.shutdown().await;
}
