//! Changes on a page whose state refers to a row.

use super::*;

const PAGE: &str = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Topic { title: string }
interface State {
  topics: Default<Topic[], []>; notes: Default<{ text: string }[], []>; chosen?: Topic;
}
const open = handler<void, State>((_, s) => { s.topics.push({ title: "First" }); });
const choose = handler<{ topic: Topic }, State>(({ topic }, s) => { s.chosen = topic; });
const note = handler<void, State>((_, s) => { s.notes.push({ text: "Milk" }); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={open(s)}>Open</button><button onClick={note(s)}>Note</button>
  {s.topics.map((topic) => <button onClick={() => choose(s)({ topic })}>Choose</button>)}
  {s.notes.map((note) => <em>{note.text}</em>)}<i>{s.chosen?.title}</i>
</main> }));"#;

#[tokio::test]
async fn a_page_keeps_the_row_that_its_state_refers_to_while_a_list_changes() {
    let mut app = Harness::install(compile(PAGE), &[1, 2]).await;
    for button in ["Open", "Note", "Choose", "Note", "Note"] {
        let answer = app.fire(0, click(button)).await;
        assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    }
    for person in [0, 1] {
        assert_eq!(texts(app.view(person), "em"), ["Milk"; 3]);
        assert_eq!(app.view(person).one("i").text, "First");
    }
    app.shutdown().await;
}
