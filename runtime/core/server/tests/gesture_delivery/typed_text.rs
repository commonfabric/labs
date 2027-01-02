//! A field shows a letter before the rest of the page knows it. A press that the
//! person makes in between sends the letter too (CLIENT-10).

use super::*;

/// `Send` passes the draft to its handler, and the name of the room, which
/// `Rename` changes.
const LETTERS: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI, type Verb,
} from "@commonfabric/pattern-language";
interface Draft { draft: PerSession<Default<string, "">> }
interface State { room: PerSpace<Default<string, "Ada">>; sent: PerSpace<Default<string, "">> }
const edit = handler<{ detail: { value: string } }, Draft>(
  ({ detail }, s) => { s.draft = detail.value; }
);
const rename = handler<void, State>((_, s) => { s.room = "Bo"; });
const send = handler<{ body: string; room: string }, State>(({ body, room }, s) => {
  s.sent = `${body} to ${room}`;
});
PART
export default pattern((s: PatternState<State PAGE>) => {
  const post = send(s);
  return { [UI]: <main>
    FORM
    <button onClick={rename(s)}>Rename</button>
    <p>{s.room}</p>
    <b>{s.sent}</b>
  </main> };
});"#;

/// The field and the button in the page itself, and in a pattern inside it.
fn sources() -> [String; 2] {
    let form = |post: &str, room: &str| {
        format!(
            "<cf-input value={{s.draft}} oncf-input={{edit(s)}} />
    <button onClick={{() => {post}({{ body: s.draft, room: {room} }})}}>Send</button>"
        )
    };
    let part = format!(
        "interface Given {{ room: string; post: Verb<{{ body: string; room: string }}> }}
const Form = pattern((s: PatternState<Draft & Given>) => ({{ [UI]: <div>{}</div> }}));",
        form("s.post", "s.room")
    );
    [
        LETTERS
            .replace("PART", "")
            .replace("PAGE", "& Draft")
            .replace("FORM", &form("post", "s.room")),
        LETTERS
            .replace("PART", &part)
            .replace("PAGE", "")
            .replace("FORM", "<Form room={s.room} post={post} />"),
    ]
}

fn type_text(text: &str) -> Gesture<'_> {
    on("cf-input", "cf-input", json!({ "value": text }))
}

/// Another person can change the page before, with or after the letter. The
/// person has not seen that change when they press, so the press does not send it.
#[tokio::test]
async fn a_press_right_after_the_last_letter_sends_the_whole_text() {
    let orders = ["never", "before", "with", "after"];
    for (source, rename) in sources()
        .iter()
        .flat_map(|source| orders.map(|order| (source, order)))
    {
        let mut app = Harness::install(compile(source), &[1, 2]).await;
        app.fire(0, type_text("See you at te")).await;
        let letter = app.make(0, type_text("See you at ten"));
        let press = app.make(0, click("Send"));
        if rename == "before" {
            app.fire(1, click("Rename")).await;
            app.shows(0, "Bo").await;
        }
        if rename == "with" {
            let other = app.submit(1, click("Rename"));
            app.send(&other).await;
            app.answer(&other).await;
            app.arrives(0).await;
            assert_eq!(app.view(0).one("p").text, "Ada");
        }
        let typed = app.submit_made(letter);
        let room = match rename {
            "before" | "with" => "Bo",
            _ => "Ada",
        };
        assert_eq!(typed.predicted.one("p").text, room);
        if rename == "after" {
            app.fire(1, click("Rename")).await;
            app.shows(0, "Bo").await;
        }
        let press = app.submit_made(press);
        let outcome = app.settle(press).await.outcome;
        let sent = &app.view(0).one("b").text;
        assert_eq!(
            sent, "See you at ten to Ada",
            "{rename} {outcome:?} {source}"
        );
        app.shutdown().await;
    }
}
