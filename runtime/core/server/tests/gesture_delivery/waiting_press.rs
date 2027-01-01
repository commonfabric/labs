//! Two presses of one person, both made before the first one has an answer
//! (CLIENT-141).

use super::*;

const TOPICS: &str = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Topic { title: string }
interface Task { number: number; done: boolean }
interface State {
  open: Default<boolean, true>;
  topics: Default<Topic[], []>;
  tasks: Default<Task[], []>;
  votes: Default<number, 0>;
  total: Default<number, 0>;
  title: PerSession<Default<string, "">>;
  picked: PerSession<Default<number, 0>>;
  step: PerSession<Default<number, 0>>;
  note: PerSession<Default<string, "">>;
}
type Edit = { detail: { value: string } };
const typed = handler<Edit, State>(({ detail }, s) => { s.title = detail.value; });
// Only the server draws random numbers, so the title stays until the answer.
const entered = handler<Edit, State>(({ detail }, s, ctx) => {
  if (detail.value === "" || ctx.random() >= 1) return;
  s.topics.push({ title: detail.value });
  s.title = "";
});
const file = handler<{ title: string }, State>(({ title }, s, ctx) => {
  if (title === "" || ctx.random() >= 1) return;
  s.topics.push({ title });
  s.title = "";
});
const strict = handler<{ title: string }, State>(({ title }, s, ctx) => {
  if (!s.open || ctx.random() >= 1) throw new Error("closed");
  s.topics.push({ title });
  s.title = "";
});
const count = handler<void, State>((_, s) => {
  const title = s.title;
  if (title === "") return;
  s.votes = s.votes + 1;
  s.topics.push({ title });
  s.title = "";
});
const trim = handler<void, State>((_, s, ctx) => {
  s.votes = s.votes + (ctx.random() >= 1 ? 0 : 1);
  s.title = s.title.trim();
});
const mark = handler<{ title: string; votes: number }, State>(({ title, votes }, s) => {
  s.topics.push({ title: `${title} ${votes}` });
});
const noted = handler<Edit, State>(({ detail }, s) => {
  s.votes = s.votes + 1;
  s.note = detail.value;
});
const close = handler<void, State>((_, s) => { s.open = false; });
const vote = handler<void, State>((_, s) => { s.votes = s.votes + 1; });
const next = handler<void, State>((_, s) => {
  s.step = s.step + 1;
  s.total = s.total + s.step;
});
const add = handler<void, State>((_, s) => {
  s.tasks.push({ number: s.tasks.length + 1, done: false });
});
const pick = handler<void, State>((_, s) => {
  const task = s.tasks.find((task) => !task.done);
  s.votes = s.votes + 1;
  s.picked = task === undefined ? 0 : task.number;
});
const finish = handler<void, State>((_, s) => {
  if (s.picked === 0) return;
  const task = s.tasks.find((task) => task.number === s.picked);
  if (task !== undefined) task.done = true;
});
export default pattern((s: PatternState<State>) => {
  const filed = file(s), strictly = strict(s), marked = mark(s);
  return { [UI]: <main>
    <cf-input value={s.title} oncf-input={typed(s)} oncf-submit={entered(s)} />
    <button onClick={() => filed({ title: s.title })}>File</button>
    <button onClick={() => strictly({ title: s.title })}>Strict</button>
    <button onClick={count(s)}>Count</button><button onClick={close(s)}>Close</button>
    <button onClick={vote(s)}>Vote</button><button onClick={next(s)}>Next</button>
    <button onClick={add(s)}>Add</button><button onClick={pick(s)}>Pick</button>
    <button onClick={finish(s)}>Finish</button><button onClick={trim(s)}>Trim</button>
    <button onClick={() => marked({ title: s.title, votes: s.votes })}>Mark</button>
    <cf-textarea value={s.note} oncf-input={noted(s)} />
    <p>{s.votes}</p><p>{s.total}</p><p>{s.tasks.filter((task) => !task.done).length}</p>
    <ol>{s.topics.map((topic) => <li>{topic.title}</li>)}</ol>
  </main> };
});"#;

#[track_caller]
fn committed(answer: &Delivery) {
    let outcome = &answer.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{outcome:?}"
    );
}

fn edit(title: &str) -> Gesture<'_> {
    on("cf-input", "cf-input", json!({ "value": title }))
}

/// Opens the page of a person who has typed "Lunch".
async fn open() -> Harness {
    let mut app = Harness::install(compile(TOPICS), &[1, 2]).await;
    app.fire(0, edit("Lunch")).await;
    app
}

/// Makes both gestures, and then lets the first one have its answer.
async fn both(app: &mut Harness, first: Gesture<'_>, second: Gesture<'_>) -> [Delivery; 2] {
    let first = app.submit(0, first);
    let second = app.submit(0, second);
    [app.settle(first).await, app.settle(second).await]
}

#[tokio::test]
async fn a_second_press_does_not_use_a_text_again() {
    for (name, sent) in [("File", false), ("Count", true)] {
        let mut app = open().await;
        let [_, second] = both(&mut app, click(name), click(name)).await;
        // The handler of "Count" reads the text itself, and finds none.
        assert_eq!(second.outcome.is_some(), sent, "{name}");
        assert_eq!(texts(app.view(1), "li"), ["Lunch"], "{name}");
        assert!(!app.view(0).refused, "{name}");
        app.shutdown().await;
    }
    let enter = || on("cf-input", "cf-submit", json!({ "value": "Lunch" }));
    let mut app = open().await;
    both(&mut app, enter(), enter()).await;
    assert_eq!(texts(app.view(1), "li"), ["Lunch"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_uses_what_the_press_before_it_chose() {
    let mut app = open().await;
    committed(&app.fire(0, click("Add")).await);
    let [_, finished] = both(&mut app, click("Pick"), click("Finish")).await;
    committed(&finished);
    assert_eq!(texts(app.view(1), "p"), ["1", "0", "0"]);

    let [_, second] = both(&mut app, click("Next"), click("Next")).await;
    committed(&second);
    assert_eq!(texts(app.view(1), "p"), ["1", "3", "0"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_with_a_newly_typed_text_does_not_wait() {
    let mut app = open().await;
    let first = app.submit(0, click("File"));
    app.submit(0, edit("Dinner"));
    let second = app.submit(0, click("File"));
    assert!(second.event.is_some());
    committed(&app.settle(first).await);
    committed(&app.settle(second).await);
    assert_eq!(texts(app.view(1), "li"), ["Lunch", "Dinner"]);
    app.shutdown().await;
}

/// The first press changes the stored number, and leaves the text as it is.
#[tokio::test]
async fn a_press_sends_the_stored_value_that_the_person_saw() {
    let mut app = open().await;
    let [_, marked] = both(&mut app, click("Trim"), click("Mark")).await;
    committed(&marked);
    assert_eq!(texts(app.view(1), "li"), ["Lunch 0"]);
    app.shutdown().await;
}

#[tokio::test]
async fn typing_does_not_wait() {
    let mut app = open().await;
    let letters = ["a", "ab"]
        .map(|text| app.submit(0, on("cf-textarea", "cf-input", json!({ "value": text }))));
    assert!(letters.iter().all(|press| press.event.is_some()));
    for letter in letters {
        committed(&app.settle(letter).await);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_repeated_press_ends_with_a_refused_one() {
    let mut app = open().await;
    let first = app.submit(0, click("Strict"));
    let second = app.submit(0, click("Strict"));
    committed(&app.fire(1, click("Close")).await);
    let answer = app.settle(first).await.outcome;
    assert!(
        matches!(answer, Some(Outcome::Refused { .. })),
        "{answer:?}"
    );
    assert!(app.settle(second).await.outcome.is_none());
    assert!(texts(app.view(1), "li").is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_without_a_field_of_the_tab_does_not_wait() {
    let mut app = open().await;
    let presses = ["File", "Vote", "Vote"].map(|name| app.submit(0, click(name)));
    assert!(presses.iter().all(|press| press.event.is_some()));
    for press in presses {
        committed(&app.settle(press).await);
    }
    assert_eq!(texts(app.view(1), "p"), ["2", "0", "0"]);
    app.shutdown().await;
}

/// The first press can change a field that decides which rows a list shows. A
/// button in a row waits only if what it sends comes from this field.
#[tokio::test]
async fn a_press_in_a_row_waits_only_for_what_it_sends() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Topic { title: string }
interface State {
  topics: Default<Topic[], []>;
  kept: Default<string, "">;
  chosen: PerSession<Default<string, "">>;
}
const add = handler<void, State>((_, s) => { s.topics.push({ title: s.topics.length === 0 ? "a" : "b" }); });
const choose = handler<void, State>((_, s) => { s.chosen = s.topics.at(0)?.title ?? ""; });
const keep = handler<{ text: string }, State>(({ text }, s) => { s.kept = text; });
const mark = handler<{ topic: Topic }, State>(({ topic }, s) => { s.kept = topic.title; });
export default pattern((s: PatternState<State>) => {
  const kept = keep(s), marked = mark(s);
  return { [UI]: <main>
    <button onClick={add(s)}>Add</button><button onClick={choose(s)}>Choose</button>
    {s.topics.filter((topic) => topic.title !== s.chosen).map((topic) => <div>
      <i>{topic.title === s.chosen ? "chosen" : topic.title}</i>
      <button onClick={() => marked({ topic })}>Row</button>
      <button onClick={() => kept({ text: topic.title })}>Title</button>
      <button onClick={() => kept({ text: topic.title.trim() })}>Trimmed</button>
      <button onClick={() => kept({ text: `${s.chosen} ${topic.title}` })}>Both</button>
    </div>)}
    <button onClick={() => kept({ text: `${s.topics.length}` })}>Count</button>
    <button onClick={() => kept({ text: s.topics.find((topic) => topic.title !== s.chosen)?.title ?? "" })}>First</button>
    <p>{s.kept}</p>
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    for _ in 0..2 {
        committed(&app.fire(0, click("Add")).await);
    }
    let mut waits = vec![];
    for name in ["Row", "Title", "Trimmed", "Both", "Count", "First"] {
        let first = app.submit(0, click("Choose"));
        let second = app.submit(0, click(name).nth(0));
        if second.event.is_none() {
            waits.push(name);
        }
        committed(&app.settle(first).await);
        app.settle(second).await;
        app.reload(0).await;
    }
    assert_eq!(waits, ["Both", "First"]);
    app.shutdown().await;
}

/// The answer to the first press takes away the buttons of all places. The
/// second one sends nothing, and the page says so.
#[tokio::test]
async fn a_press_says_that_its_button_is_gone() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface State {
  places: Default<{ name: string }[], []>;
  taken: Default<{ name: string; ticket: number }[], []>;
  held: PerSession<Default<string, "">>;
}
const lay = handler<void, State>((_, s) => {
  s.places.push({ name: "a" });
  s.places.push({ name: "b" });
});
const hold = handler<void, State>((_, s) => { s.held = "x"; });
// Only the server can draw the ticket, so both buttons stay until its answer.
const take = handler<{ name: string }, State>(({ name }, s, ctx) => {
  if (s.held === "" || s.places.length === 0) throw new Error("Nothing to place.");
  s.taken.push({ name, ticket: ctx.random() });
  s.held = "";
});
export default pattern((s: PatternState<State>) => {
  const taken = take(s);
  return { [UI]: <main>
    <button onClick={lay(s)}>Lay</button><button onClick={hold(s)}>Hold</button>
    {s.held !== "" && <div>{s.places.map((place) =>
      <button onClick={() => taken({ name: place.name })}>{place.name}</button>)}</div>}
    {s.taken.map((place) => <p>{place.name}</p>)}
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    committed(&app.fire(0, click("Lay")).await);
    app.fire(0, click("Hold")).await;
    let first = app.submit(0, click("a"));
    let second = app.submit(0, click("b"));
    assert!(second.event.is_none());
    assert!(!second.predicted.refused);
    committed(&app.settle(first).await);
    let second = app.settle(second).await;
    assert!(second.outcome.is_none(), "{:?}", second.outcome);
    assert!(app.view(0).refused);
    assert_eq!(texts(app.view(0), "p"), ["a"]);
    app.shutdown().await;
}
