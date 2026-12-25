//! What a page receives must not depend on rows that its person may not see
//! (LABEL-81).

use super::*;
use commonfabric_core_server::protocol::ServerMessage;

/// Each person sees only their own notes.
const NOTES: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler,
  listWithSkip, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface Note { text: string }
interface State { notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>> }
const add = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
export default pattern((s: PatternState<State>) => {
  const send = add(s);
  return { [UI]: <main>
    <button onClick={() => send({ text: "apple" })}>Apple</button>
    <button onClick={() => send({ text: "berry" })}>Berry</button>
    {listWithSkip(s.notes).map((note) => <p>{note.text}</p>)}
  </main> };
});"#;

/// The content of each message, except for frames that bring none. Each row ID is
/// replaced by its number in the order in which the page met it.
fn rows(app: &Harness, viewer: usize) -> Vec<Vec<u8>> {
    let mut names: Vec<[u8; 32]> = vec![];
    let mut found = vec![];
    let mut add = |bytes: &[u8], delta: bool| {
        // A frame starts with the number of its edits.
        if delta && bytes.first_chunk().is_none_or(|edits| *edits == [0; 4]) {
            return;
        }
        for id in commonfabric_core_abi::resolve::released_rows(bytes, delta).unwrap() {
            if !names.contains(&id) {
                names.push(id);
            }
        }
        let mut bytes = bytes.to_vec();
        for (number, id) in (1u8..).zip(&names) {
            while let Some(at) = bytes.windows(32).position(|part| part == id) {
                bytes[at..at + 32].fill(number);
            }
        }
        found.push(bytes);
    };
    for message in app.received(viewer) {
        match message {
            ServerMessage::First(first) => {
                assert!(first.support_rows.iter().all(|byte| *byte == 0));
                add(&first.rows, false);
            }
            ServerMessage::Frame(frame) => {
                for delta in &frame.deltas {
                    add(&delta.delta, true);
                }
            }
            _ => panic!("{message:?}"),
        }
    }
    found
}

/// The first person adds three notes, reloads the page, and adds a fourth one.
/// The second person has `hidden` notes before each of them.
async fn receives(hidden: usize) -> Vec<Vec<u8>> {
    let mut app = Harness::install(compile(NOTES), &[1, 2]).await;
    for count in 1..=4 {
        for _ in 0..hidden {
            app.fire(1, click("Berry")).await;
        }
        app.fire(0, click("Apple")).await;
        assert_eq!(texts(app.view(0), "p"), vec!["apple"; count]);
        if count == 3 {
            app.reload(0).await;
        }
    }
    let received = rows(&app, 0);
    app.shutdown().await;
    received
}

#[tokio::test]
async fn a_page_receives_the_same_rows_with_and_without_hidden_ones() {
    assert_eq!(receives(0).await, receives(2).await);
}
