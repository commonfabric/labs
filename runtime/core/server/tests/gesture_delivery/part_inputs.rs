//! What a page passes to a pattern that the server draws.

use super::*;
use commonfabric_core_server::protocol::ServerMessage;

/// `Card` keeps a counter, so the server draws it. The page itself uses the title
/// and, when `Pick` is pressed, the code. Only `Card` shows the rest. `Copy` gives
/// the page's handler the row, from which it reads the text.
const PAGE: &str = r#"
import {
  type Default, generateText, handler, pattern, type PatternState, type PerSpace, UI,
} from "@commonfabric/pattern-language";
type Size = { unit: string; notes: string[]; count: number };
interface Item { title: string; code: string; text: string; more?: string; words: string[]; size: Size }
interface State { items: PerSpace<Default<Item[], []>>; picked: PerSpace<Default<string, "">> }
const add = handler<void, State>((_, s) => { s.items.push({
  title: "the title", code: "the code", text: "first text", more: "more text",
  words: ["one word", "two words"], size: { unit: "the unit", notes: ["the note"], count: 7 },
}); });
const change = handler<void, State>((_, s) => {
  const first = s.items.at(0);
  if (first !== undefined) { first.text = "second text"; first.more = undefined; }
});
const pick = handler<{ code: string }, State>(({ code }, s) => { s.picked = code; });
const copy = handler<{ item: Item }, State>(({ item }, s) => {
  s.picked = item.text === "" ? "no text" : item.text;
});
interface Taps { taps: PerSpace<Default<number, 0>> }
const tap = handler<void, Taps>((_, s) => { s.taps += 1; });
const Card = pattern((s: PatternState<Item & Taps>) => ({ [UI]: <div>
  <h3>{s.title} {s.code}</h3><b>{s.text}</b><i>{s.more ?? "none"}</i><h4>{s.words.join(", ")}</h4>
  <h5>{s.size.unit} {s.size.notes.join(", ")} {s.size.count}</h5>
  <button onClick={tap(s)}>Tap</button><h6>{s.taps}</h6>
</div> }));
const Outer = pattern((s: PatternState<Item>) => ({ [UI]: <p>
  <Card title={s.title} code={s.code} text={s.text} more={s.more} words={s.words} size={s.size}/>
</p> }));
export default pattern((s: PatternState<State>) => { const picks = pick(s); const copies = copy(s); return { [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={change(s)}>Change</button>
  <em>{s.picked}</em>
  {s.items.map((item) => <section>
    <h2>{item.title}</h2>
    <PART title={item.title} code={item.code} text={item.text} more={item.more}
      words={item.words} size={item.size}/>
    <button onClick={() => picks({ code: item.code })}>Pick</button>
    <button onClick={() => copies({ item })}>Copy</button>
  </section>)}ANSWER
</main> }; });"#;

/// The directory serves a page that asks a model, and the engine one that does not.
const ANSWER: &str = r#"<h1>{generateText({ prompt: "" }).result ?? "idle"}</h1>"#;

/// How often the page has a text as the server sends it to a new session.
async fn sent(app: &Harness, text: &str) -> usize {
    let page = ServerMessage::First(app.first(1).await);
    gesture::times(&page.encode().unwrap(), text)
}

/// Opens the page for two persons. Its source is saved as revision 2.
async fn open(source: &str) -> Harness {
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    installed::writer(dir.path(), 7, 2);
    Harness::start(dir, compiled, &[1, 2]).await
}

#[tokio::test]
async fn a_page_sends_what_only_a_drawn_pattern_shows_once() {
    for (part, answer) in [
        ("Card", ""),
        ("Outer", ""),
        ("Card", ANSWER),
        ("Outer", ANSWER),
    ] {
        let source = PAGE.replace("PART", part).replace("ANSWER", answer);
        let mut app = open(&source).await;
        app.fire(0, click("Add")).await;
        for text in [
            "first text",
            "more text",
            "one word",
            "two words",
            "the unit",
            "the note",
        ] {
            assert_eq!(sent(&app, text).await, 1, "{text} {part} {answer}");
        }
        // The page shows the title, and its own button passes the code.
        for text in ["the title", "the code"] {
            assert_eq!(sent(&app, text).await, 2, "{text} {part} {answer}");
        }
        app.reload(1).await;
        for (tag, text) in [
            ("h2", "the title"),
            ("h3", "the title the code"),
            ("b", "first text"),
            ("i", "more text"),
            ("h4", "one word, two words"),
            ("h5", "the unit the note 7"),
        ] {
            for person in [0, 1] {
                assert_eq!(texts(app.view(person), tag), [text], "{part} {answer}");
            }
        }
        // The page's own handler reads the full text of the row. Until the server
        // answers, the page does not take the empty column for the text.
        let copied = app.fire(1, click("Copy")).await;
        assert_eq!(texts(&copied.submission.predicted, "em"), [""]);
        assert_eq!(texts(app.view(1), "em"), ["first text"]);
        app.fire(1, click("Pick")).await;
        app.fire(1, click("Tap")).await;
        app.fire(1, click("Change")).await;
        // The other page got the change and the answer to its own refresh. Each has
        // the text in the window of `Card` alone.
        assert_eq!(app.times_received(0, "second text"), 2, "{part} {answer}");
        for person in [0, 1] {
            for (tag, text) in [
                ("em", "the code"),
                ("h6", "1"),
                ("b", "second text"),
                ("i", "none"),
                ("h4", "one word, two words"),
            ] {
                assert_eq!(texts(app.view(person), tag), [text], "{part} {answer}");
            }
        }
        app.shutdown().await;
    }
}

/// The browser draws a pattern without state of its own from the page's rows.
#[tokio::test]
async fn a_page_keeps_what_the_browser_passes_to_a_pattern() {
    let source = r#"
import { type Default, generateText, handler, pattern, type PatternState, type PerSpace, UI }
  from "@commonfabric/pattern-language";
interface Item { text: string }
interface State { items: PerSpace<Default<Item[], []>> }
const add = handler<void, State>((_, s) => { s.items.push({ text: "first text" }); });
const Card = pattern((s: PatternState<Item>) => ({ [UI]: <b>{s.text}</b> }));
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>{s.items.map((item) => <Card text={item.text}/>)}ANSWER
</main> }));"#;
    for answer in ["", ANSWER] {
        let compiled = compile(&source.replace("ANSWER", answer));
        let mut app = Harness::everyone_writes(compiled, &[1, 2]).await;
        app.fire(0, click("Add")).await;
        assert_ne!(sent(&app, "first text").await, 0, "{answer}");
        app.reload(1).await;
        for person in [0, 1] {
            assert_eq!(texts(app.view(person), "b"), ["first text"], "{answer}");
        }
        app.shutdown().await;
    }
}

/// The browser starts to draw a pattern in an open page when an update takes the
/// pattern's own state away. The page then gets the text. The other way works too.
#[tokio::test]
async fn an_update_brings_what_the_browser_needs_to_draw_a_pattern() {
    let own = r#"
import { type Default, generateText, handler, pattern, type PatternState, type PerSpace, UI }
  from "@commonfabric/pattern-language";
interface Item { text: string }
interface State { items: PerSpace<Default<Item[], []>> }
interface Taps { taps: PerSpace<Default<number, 0>> }
const add = handler<void, State>((_, s) => { s.items.push({ text: "first text" }); });
const Card = pattern((s: PatternState<Item & Taps>) => ({ [UI]: <b>{s.text}<i>{s.taps}</i></b> }));
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>{s.items.map((item) => <Card text={item.text}/>)}ANSWER
</main> }));"#;
    let plain = own.replace(" & Taps", "").replace("<i>{s.taps}</i>", "");
    for answer in ["", ANSWER] {
        let [own, plain] = [own, &plain].map(|page| page.replace("ANSWER", answer));
        for connected in [true, false] {
            for (from, to, count) in [(&own, &plain, 0), (&plain, &own, 1)] {
                let mut app = open(from).await;
                app.fire(0, click("Add")).await;
                let lock = compile(from).updated_lock;
                app.update(to, lock, 2, connected).await;
                for person in [0, 1] {
                    let view = app.view(person);
                    assert!(view.one("b").text.starts_with("first text"), "{to}");
                    assert_eq!(view.all("i").count(), count, "{to}");
                }
                app.shutdown().await;
            }
        }
    }
}
