//! What a page shows of a list of the tab (CLIENT-32, CLIENT-53).

use super::*;

/// `VIEW` is the content of the page.
const PAGE: &str = r#"
import { type Default, generateText, isUnavailable, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Guest { name: string; invited: Default<boolean, false> }
interface Topic { title: string }
interface State {
  topics: Default<Topic[], []>;
  count: Default<number, 0>;
  guests: PerSession<Default<Guest[], []>>;
}
const add = handler<{ name: string }, State>(({ name }, s) => { s.guests.push({ name }); });
const invite = handler<{ guest: Guest }, State>(({ guest }) => { guest.invited = !guest.invited; });
const drop = handler<{ guest: Guest }, State>(({ guest }, s) => { s.guests.remove(guest); });
const save = handler<{ guest: Guest }, State>(({ guest }, s) => { s.topics.push({ title: guest.name }); });
const take = handler<{ guest: Guest }, State>(({ guest }, s) => { s.count = 3; s.guests.remove(guest); });
const file = handler<void, State>((_, s) => { s.topics.push({ title: "Lunch" }); });
const raise = handler<void, State>((_, s) => { s.count = s.count + 5; });
export default pattern((s: PatternState<State>) => {
  const added = add(s), invited = invite(s), dropped = drop(s), saved = save(s), taken = take(s);
  const longest = Math.max(...s.topics.map((topic) => topic.title.length));
  const names = s.guests.map((guest) => guest.name).join("");
  return { [UI]: <main>
    <button onClick={() => added({ name: "Ana" })}>Add Ana</button>
    <button onClick={() => added({ name: "Ben" })}>Add Ben</button>
    <button onClick={file(s)}>File</button>
    <button onClick={raise(s)}>Raise</button>
    VIEW
  </main> };
});"#;

/// The page, served by the engine and by the directory.
async fn pages(view: &str) -> [Harness; 2] {
    let answer = r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#;
    let [first, second] =
        ["", answer].map(|answer| compile(&PAGE.replace("VIEW", &format!("{view}{answer}"))));
    [
        Harness::install(first, &[1, 1]).await,
        Harness::install(second, &[1, 1]).await,
    ]
}

const ROWS: &str = r#"{s.guests.map((guest) => <p>
  {guest.name}{guest.invited ? " is invited" : ""}
  <button onClick={() => invited({ guest })}>Invite {guest.name}</button>
  <button onClick={() => dropped({ guest })}>Drop {guest.name}</button>
  <button onClick={() => saved({ guest })}>Save {guest.name}</button>
  <button onClick={() => taken({ guest })}>Take {guest.name}</button>
</p>)}<em>{s.count}</em>{s.topics.map((topic) => <i>{topic.title}</i>)}"#;

fn buttons(view: &View, name: &str) -> usize {
    view.all("button")
        .filter(|button| button.text == name)
        .count()
}

#[tokio::test]
async fn a_page_draws_the_rows_of_a_list_of_the_tab() {
    for mut app in pages(ROWS).await {
        assert_eq!(app.view(0).all("p").count(), 0);
        app.fire(0, click("Add Ana")).await;
        app.fire(0, click("Add Ben")).await;
        for name in ["Invite Ana", "Invite Ben"] {
            assert_eq!(buttons(app.view(0), name), 1, "{name}");
        }
        // The other tab of the person has a list of its own.
        assert_eq!(app.view(1).all("p").count(), 0);

        // The handlers get the row that the person pressed.
        app.fire(0, click("Invite Ben")).await;
        let shown = texts(app.view(0), "p").concat();
        assert_eq!(shown.matches("is invited").count(), 1, "{shown}");
        app.fire(0, click("Save Ben")).await;
        assert_eq!(texts(app.view(0), "i"), ["Ben"]);
        app.fire(0, click("Drop Ana")).await;
        assert_eq!(buttons(app.view(0), "Invite Ana"), 0);
        let shown = texts(app.view(0), "p").concat();
        assert!(shown.contains("Ben is invited"), "{shown}");
        app.fire(0, click("Take Ben")).await;
        assert_eq!(app.view(0).one("em").text, "3");
        assert_eq!(app.view(0).all("p").count(), 0);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_page_counts_the_rows_of_a_list_of_the_tab() {
    let view = r#"
      <p>{s.guests.length} guests</p>
      <p>{s.guests.filter((guest) => guest.invited).length} invited</p>
      <p>{s.guests.map((guest) => guest.name).join(", ")}</p>
      {s.guests.length === 0 ? <i>Nobody</i> : <i>Somebody</i>}"#;
    for mut app in pages(view).await {
        assert_eq!(texts(app.view(0), "p"), ["0 guests", "0 invited", ""]);
        assert_eq!(app.view(0).one("i").text, "Nobody");
        app.fire(0, click("Add Ana")).await;
        app.fire(0, click("Add Ben")).await;
        assert_eq!(
            texts(app.view(0), "p"),
            ["2 guests", "0 invited", "Ana, Ben"]
        );
        assert_eq!(app.view(0).one("i").text, "Somebody");
        assert_eq!(app.view(1).one("i").text, "Nobody");
        app.shutdown().await;
    }
}

/// The page holds no row of `topics`, so the server computes what reads them.
#[tokio::test]
async fn a_page_joins_its_own_counts_with_those_of_the_server() {
    let view = r#"
      <p>{s.topics.length} topics and {s.guests.length} guests</p>
      <p>{s.topics.map((topic) => topic.title).join(", ")}</p>
      {s.topics.map((topic) => <i>{topic.title}</i>)}"#;
    for mut app in pages(view).await {
        app.fire(0, click("Add Ana")).await;
        assert_eq!(texts(app.view(0), "p"), ["0 topics and 1 guests", ""]);
        app.fire(0, click("File")).await;
        app.fire(0, click("Add Ben")).await;
        assert_eq!(texts(app.view(0), "p"), ["1 topics and 2 guests", "Lunch"]);
        assert_eq!(texts(app.view(0), "i"), ["Lunch"]);
        app.shows(1, "1 topics and 0 guests").await;
        assert_eq!(texts(app.view(1), "p"), ["1 topics and 0 guests", "Lunch"]);
        app.shutdown().await;
    }
}

/// An expression that asks whether a value is available must not take a stored
/// value that the page lacks for one that failed.
#[tokio::test]
async fn a_page_does_not_say_that_a_value_of_the_server_is_unavailable() {
    let view = r#"
      <p>{`${s.guests.length} guests, ${isUnavailable(longest) ? "no topic" : longest}`}</p>
      <p>{isUnavailable(names) ? "no names" : names}</p>
      <p>{s.guests.length > 0 || s.topics.length > 0 ? "some" : "none"}</p>"#;
    for mut app in pages(view).await {
        app.fire(0, click("File")).await;
        assert_eq!(texts(app.view(0), "p"), ["0 guests, 5", "", "some"]);
        app.fire(0, click("Add Ana")).await;
        // The first needs both lists, so it keeps the server's count of guests.
        assert_eq!(texts(app.view(0), "p"), ["0 guests, 5", "Ana", "some"]);
        app.shutdown().await;
    }
}

/// Nobody holds all that such an expression needs, so it shows the server's
/// result, which counts no row of the tab.
#[tokio::test]
async fn an_expression_over_the_tab_and_the_space_shows_the_values_of_the_space_only() {
    let view = "<p>{s.topics.length + s.guests.length}</p><p>{s.guests.length}</p>
      <p>{s.count + s.guests.length}</p>
      {s.guests.map((guest) => <i>{guest.name} {s.count}</i>)}";
    // Only the engine delivers the stored field `count` to the browser.
    let expected = [("6", vec!["Ana 5"]), ("5", vec![])];
    for (mut app, (sum, names)) in pages(view).await.into_iter().zip(expected) {
        app.fire(0, click("Add Ana")).await;
        app.fire(0, click("File")).await;
        app.fire(0, click("Raise")).await;
        assert_eq!(texts(app.view(0), "p"), ["1", "1", sum]);
        assert_eq!(texts(app.view(0), "i"), names);
        app.shutdown().await;
    }
}

/// Another part of the page reads stored rows.
#[tokio::test]
async fn an_embedded_pattern_shows_the_rows_of_its_own_list() {
    let source = r#"
import { type Default, generateText, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Guest { name: string }
interface Topic { title: string }
interface Party { guests: PerSession<Default<Guest[], []>> }
const add = handler<void, Party>((_, s) => { s.guests.push({ name: "Ana" }); });
const Guests = pattern((s: PatternState<Party>) => ({ [UI]: <section>
  <button onClick={add(s)}>Add</button>
  <p>{s.guests.length} guests</p>{s.guests.map((guest) => <i>{guest.name}</i>)}
</section> }));
interface State { topics: Default<Topic[], []> }
const file = handler<void, State>((_, s) => { s.topics.push({ title: "Lunch" }); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={file(s)}>File</button><Guests />
  {s.topics.map((topic) => <b>{topic.title}</b>)}ANSWER
</main> }));"#;
    for answer in ["", r#"{generateText({ prompt: "" }).result ?? "idle"}"#] {
        let plan = compile(&source.replace("ANSWER", answer));
        let mut app = Harness::install(plan, &[1, 1]).await;
        app.fire(0, click("Add")).await;
        app.fire(0, click("File")).await;
        assert_eq!(texts(app.view(0), "p"), ["1 guests"]);
        assert_eq!(texts(app.view(0), "i"), ["Ana"]);
        app.shows(1, "Lunch").await;
        assert_eq!(texts(app.view(1), "p"), ["0 guests"]);
        app.shutdown().await;
    }
}

/// Only the server knows the current result of a call with a key. A field
/// that needs both that result and a list keeps the server's count.
#[tokio::test]
async fn a_list_of_the_tab_keeps_the_answer_of_a_call_with_a_key() {
    let source = r#"
import { type Default, handler, once, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface State { count: Default<number, 0>; guests: PerSession<Default<{ name: string }[], []>> }
const start = handler<void, State>((_, s) => { s.count = 7; });
const add = handler<void, State>((_, s) => { s.guests.push({ name: "Ana" }); });
const ask = handler<{ by: number }, State>(({ by }) => `answer ${by}`);
export default pattern((s: PatternState<State>) => {
  const asking = ask(s);
  const asked = once<string>(asking, { by: s.count }, s.count);
  return { asking, [UI]: <main>
    <button onClick={start(s)}>Start</button>
    <button onClick={add(s)}>Add</button>
    <p>{asked.result ?? "none"}</p>
    <p>{s.guests.length}</p>
    <p>{`${s.guests.length} ${asked.result ?? "none"}`}</p>
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    app.fire(0, click("Start")).await;
    app.shows(0, "answer 7").await;
    app.fire(0, click("Add")).await;
    assert_eq!(texts(app.view(0), "p"), ["answer 7", "1", "0 answer 7"]);
    app.shutdown().await;
}
