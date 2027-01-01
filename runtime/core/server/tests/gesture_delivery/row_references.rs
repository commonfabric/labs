//! Presses on a page whose rows refer to other rows.

use super::{given_inputs::Made, *};

/// `COMMENTS` shows the comments, each of which refers to a topic.
const PAGE: &str = r#"
import {
  type Default, handler, type InstanceRef, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
interface Topic { title: string; votes: Default<number, 0> }
interface Comment { topic: Topic; text: string; liked: Default<boolean, false> }
interface State {
  cards: Default<{ card: InstanceRef<{ title: string }> }[], []>;
  topics: Default<Topic[], []>; comments: Default<Comment[], []>;
  chosen?: Topic; count: Default<number, 0>; notes: Default<{ text: string }[], []>;
}
const open = handler<void, State>((_, s) => { s.topics.push({ title: "First" }); });
const write = handler<{ topic: Topic }, State>(({ topic }, s) => {
  s.comments.push({ topic, text: "Yes" });
});
const like = handler<{ comment: Comment }, State>(({ comment }) => {
  comment.liked = true;
  comment.topic.votes = comment.topic.votes + 1;
});
const choose = handler<{ topic: Topic }, State>(({ topic }, s) => { s.chosen = topic; });
const count = handler<void, State>((_, s) => { s.count = s.count + 1; });
const note = handler<void, State>((_, s) => { s.notes.push({ text: "Milk" }); });
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 60; i++) s.topics.push({ title: "Another" });
});
const clear = handler<void, State>((_, s) => {
  for (const topic of s.topics.slice(2)) s.topics.remove(topic);
  s.chosen = undefined;
});
const second = handler<void, State>((_, s) => {
  for (const topic of s.topics.slice(2)) s.topics.remove(topic);
  s.chosen = s.topics.at(1);
});
const rename = handler<void, State>((_, s) => {
  for (const topic of s.topics.slice(2)) s.topics.remove(topic);
  if (s.chosen !== undefined) s.chosen.title = "Renamed";
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={open(s)}>Open</button><button onClick={count(s)}>Count</button>
  <button onClick={note(s)}>Note</button>{s.notes.map((note) => <em>{note.text}</em>)}
  <button onClick={fill(s)}>Fill</button><button onClick={clear(s)}>Clear</button>
  <button onClick={second(s)}>Second</button><button onClick={rename(s)}>Rename</button><b>{s.count}</b><i>{s.chosen?.title}</i>
  INSTANCES
  <ul>{s.topics.map((topic) => <li>{topic.title}
    <button onClick={() => write(s)({ topic })}>Write</button>
    <button onClick={() => choose(s)({ topic })}>Choose</button>
  </li>)}</ul>
  COMMENTS
</main> }));"#;

const COMMENTS: &str = r#"{s.comments.map((comment) => <p>
  {comment.topic.title}: {comment.text} {comment.topic.votes}{comment.liked ? "!" : ""}
  <button onClick={() => like(s)({ comment })}>Like</button>
</p>)}"#;

/// The page with this part, evaluated by the engine and, as the page of another
/// instance with a list of instances, by the directory.
async fn pages(comments: &str) -> [Harness; 2] {
    let instances = "<ol>{s.cards.map((c) => <li>{c.card}</li>)}</ol>";
    let [engine, directory] = ["", instances].map(|instances| {
        let page = PAGE.replace("INSTANCES", instances);
        page.replace("COMMENTS", comments)
    });
    [
        Harness::install(compile(&engine), &[1, 2]).await,
        Made::of(&directory, &[]).await.app,
    ]
}

async fn press(app: &mut Harness, button: &str) {
    let answer = app.fire(0, click(button)).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
}

#[tokio::test]
async fn a_press_changes_a_row_and_the_row_that_it_refers_to_at_once() {
    for mut app in pages(COMMENTS).await {
        press(&mut app, "Open").await;
        press(&mut app, "Write").await;
        let submitted = app.submit(0, click("Like"));
        let shown = ["First: Yes 1!Like"];
        assert_eq!(texts(app.view(0), "p"), shown);
        app.settle(submitted).await;
        for person in [0, 1] {
            assert_eq!(texts(app.view(person), "p"), shown);
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_new_row_shows_at_once_a_field_of_the_row_that_it_refers_to() {
    for mut app in pages(COMMENTS).await {
        let opened = app.submit(0, click("Open"));
        let written = app.submit(0, click("Write"));
        let shown = ["First: Yes 0Like"];
        assert_eq!(texts(app.view(0), "p"), shown);
        app.settle(opened).await;
        app.settle(written).await;
        for person in [0, 1] {
            assert_eq!(texts(app.view(person), "p"), shown);
        }
        app.shutdown().await;
    }
}

/// The text in `b` and that in `i`.
fn chosen(app: &Harness, person: usize) -> [&str; 2] {
    ["b", "i"].map(|tag| app.view(person).one(tag).text.as_str())
}

/// The state of the page is a row too, and it refers to the chosen topic.
#[tokio::test]
async fn a_press_uses_at_once_a_state_that_refers_to_a_row() {
    for mut app in pages("").await {
        press(&mut app, "Open").await;
        press(&mut app, "Choose").await;
        let submitted = app.submit(0, click("Count"));
        assert_eq!(chosen(&app, 0), ["1", "First"]);
        app.settle(submitted).await;
        for person in [0, 1] {
            assert_eq!(chosen(&app, person), ["1", "First"]);
        }
        app.shutdown().await;
    }
}

/// The page gets no row without the one that it refers to.
#[tokio::test]
async fn a_page_opens_with_a_state_that_refers_to_a_row_of_a_long_list() {
    for mut app in pages("").await {
        for button in ["Open", "Choose", "Fill", "Count"] {
            press(&mut app, button).await;
        }
        for person in [0, 1] {
            assert_eq!(chosen(&app, person), ["1", "First"]);
            app.reload(person).await;
            assert_eq!(chosen(&app, person), ["1", "First"]);
        }
        press(&mut app, "Count").await;
        assert_eq!(chosen(&app, 0), ["2", "First"]);
        app.shutdown().await;
    }
}

/// With the same press the page gets the whole list again, and the state or the
/// row that it refers to changes.
#[tokio::test]
async fn a_page_gets_a_list_again_while_its_state_changes() {
    for (button, title) in [("Clear", ""), ("Second", "Another"), ("Rename", "Renamed")] {
        for mut app in pages("").await {
            for button in ["Open", "Choose", "Fill", button] {
                press(&mut app, button).await;
            }
            for person in [0, 1] {
                assert_eq!(chosen(&app, person), ["0", title]);
                assert_eq!(texts(app.view(person), "li").len(), 2);
            }
            let submitted = app.submit(0, click("Count"));
            assert_eq!(chosen(&app, 0), ["1", title]);
            app.settle(submitted).await;
            assert_eq!(chosen(&app, 1), ["1", title]);
            app.shutdown().await;
        }
    }
}

#[tokio::test]
async fn a_page_keeps_the_row_that_its_state_refers_to_while_a_list_changes() {
    for mut app in pages("").await {
        for button in ["Open", "Note", "Choose", "Note", "Note"] {
            press(&mut app, button).await;
        }
        for person in [0, 1] {
            assert_eq!(texts(app.view(person), "em"), ["Milk"; 3]);
            assert_eq!(chosen(&app, person), ["0", "First"]);
        }
        app.shutdown().await;
    }
}
