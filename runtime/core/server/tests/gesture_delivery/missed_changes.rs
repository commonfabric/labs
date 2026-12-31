//! What a page shows after it missed a change while it had no connection
//! (SERVER-18).

use super::*;
use commonfabric_core_server::protocol::ServerMessage;

const PAGE: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
interface Line { note?: string; done: Default<boolean, false> }
interface State { DECLARE }
PART
const start = handler<void, State>((_, s) => { START });
const set = handler<void, State>((_, s) => { SET });
const clear = handler<void, State>((_, s) => { CLEAR });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <p>SHOW</p>
  <button onClick={start(s)}>Start</button>
  <button onClick={set(s)}>Set</button>
  <button onClick={clear(s)}>Clear</button>
</main> }));"#;

const PART: &str = "const Label = pattern((s: PatternState<{ text: string }>) => \
    ({ [UI]: <i>{s.text}</i> }));";

/// A field that begins with its default or without a value. `set` gives it
/// another value, and `clear` restores the beginning.
struct Field {
    declare: &'static str,
    start: &'static str,
    set: &'static str,
    clear: &'static str,
    show: &'static str,
    shown_set: &'static str,
    shown_clear: &'static str,
}

const LINES: &str = "lines: SCOPE<Default<Line[], []>>;";
// The window cases below add a random draw to each list handler.
const LINE: &str = "if (s.lines.length === 0) s.lines.push({ done: false });";

const FIELDS: [Field; 7] = [
    Field {
        declare: r#"value: SCOPE<Default<string, "none">>;"#,
        start: "",
        set: r#"s.value = "some";"#,
        clear: r#"s.value = "none";"#,
        show: "{s.value}",
        shown_set: "some",
        shown_clear: "none",
    },
    Field {
        declare: "value: SCOPE<Default<number, 0>>;",
        start: "",
        set: "s.value = 1;",
        clear: "s.value = 0;",
        show: "{s.value}",
        shown_set: "1",
        shown_clear: "0",
    },
    Field {
        declare: "value: SCOPE<Default<boolean, true>>;",
        start: "",
        set: "s.value = false;",
        clear: "s.value = true;",
        show: r#"{s.value ? "yes" : "no"}"#,
        shown_set: "no",
        shown_clear: "yes",
    },
    Field {
        declare: "value?: SCOPE<string>;",
        start: "",
        set: r#"s.value = "some";"#,
        clear: "s.value = undefined;",
        show: r#"{s.value ?? "none"}"#,
        shown_set: "some",
        shown_clear: "none",
    },
    // A pattern inside the page shows the field.
    Field {
        declare: r#"value: SCOPE<Default<string, "none">>;"#,
        start: "",
        set: r#"s.value = "some";"#,
        clear: r#"s.value = "none";"#,
        show: "<Label text={s.value} />",
        shown_set: "some",
        shown_clear: "none",
    },
    Field {
        declare: LINES,
        start: LINE,
        set: "for (const line of s.lines) line.done = true;",
        clear: "for (const line of s.lines) line.done = false;",
        show: r#"{s.lines.map((line) => <b>{line.done ? "yes" : "no"}</b>)}"#,
        shown_set: "yes",
        shown_clear: "no",
    },
    Field {
        declare: LINES,
        start: LINE,
        set: r#"for (const line of s.lines) line.note = "some";"#,
        clear: "for (const line of s.lines) line.note = undefined;",
        show: r#"{s.lines.map((line) => <b>{line.note ?? "none"}</b>)}"#,
        shown_set: "some",
        shown_clear: "none",
    },
];

impl Field {
    fn page(&self, scope: &str) -> CompiledPlan {
        let start = if self.start.is_empty() {
            self.clear
        } else {
            self.start
        };
        let part = if self.show.contains("<Label") {
            PART
        } else {
            ""
        };
        let source = PAGE
            .replace("PART", part)
            .replace("DECLARE", self.declare)
            .replace("SCOPE", scope)
            .replace("START", start)
            .replace("SET", self.set)
            .replace("CLEAR", self.clear)
            .replace("SHOW", self.show);
        // Keep a window through reconnect for every edit of this list.
        let source = if self.start == LINE {
            source.replace(
                "((_, s) => {",
                "((_, s, ctx) => { if (ctx.random() < 0) return;",
            )
        } else {
            source
        };
        compile(&source)
    }
}

async fn press(app: &mut Harness, viewer: usize, button: &str) {
    let pressed = app.fire(viewer, click(button)).await;
    let committed = matches!(pressed.outcome, Some(Outcome::Committed { .. }));
    assert!(committed, "{button}: {:?}", pressed.outcome);
}

/// Changes each field while the first page has no connection. Checks what the
/// page shows afterwards.
async fn shows_what_it_missed(scope: &str, viewers: [u8; 2], fresh: bool) {
    let mut wrong = Vec::new();
    for field in &FIELDS {
        let mut app = if fresh {
            if field.declare != LINES {
                continue;
            }
            let local = Field {
                start: "s.lines.push({ done: false });",
                ..*field
            };
            Harness::install(local.page(scope), &viewers).await
        } else {
            Harness::install(field.page(scope), &viewers).await
        };
        press(&mut app, 1, "Start").await;
        for (missed, expected) in [
            (&["Set"][..], field.shown_set),
            (&["Clear"][..], field.shown_clear),
            (&["Set", "Clear"][..], field.shown_clear),
        ] {
            app.disconnect(0).await;
            for button in missed {
                press(&mut app, 1, button).await;
            }
            assert_eq!(app.view(1).one("p").text, expected);
            let answer = app.reconnect(0).await;
            let shown = &app.view(0).one("p").text;
            let delivery = matches!(
                (&answer, fresh),
                (ServerMessage::Frame(_), false) | (ServerMessage::First(_), true)
            );
            if shown != expected || !delivery {
                wrong.push(format!(
                    "{} {} {missed:?}: shows {shown}, received {answer:?}",
                    field.declare, field.show
                ));
            }
        }
        app.shutdown().await;
    }
    assert!(wrong.is_empty(), "{scope}: {wrong:#?}");
}

#[tokio::test]
async fn a_page_that_reconnects_shows_the_shared_values_that_changed() {
    shows_what_it_missed("PerSpace", [1, 2], false).await;
}

/// A position cannot tell the server whether the page last held the input
/// rows of a short list or a window of a longer one.
#[tokio::test]
async fn a_page_that_reconnects_gets_a_fresh_list_when_it_can_hold_rows() {
    shows_what_it_missed("PerSpace", [1, 2], true).await;
}

/// The two pages belong to one person.
#[tokio::test]
async fn a_page_that_reconnects_shows_the_personal_values_that_changed() {
    shows_what_it_missed("PerUser", [1, 1], false).await;
}

#[tokio::test]
async fn a_page_that_reconnects_shows_what_changed_in_an_instance_on_it() {
    let mut app = mounted_members().await;
    for shown in ["Pinned", "Note"] {
        app.disconnect(0).await;
        press(&mut app, 1, "Note").await;
        app.reconnect(0).await;
        for viewer in 0..2 {
            assert_eq!(app.view(viewer).one("nav").text, "NotePoll");
            let note = app.watch_provider("Note", viewer as u8 + 1).await;
            assert_eq!(app.view(note).one("strong").text, shown);
        }
    }
    app.shutdown().await;
}

/// Each person can read only the reviews that they wrote.
const REVIEWS: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler,
  listWithSkip, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface Review { text: string }
interface State { reviews: AllowListingSkip<Confidential<Default<Review[], []>, Own>> }
const add = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.reviews.push({ text });
});
export default pattern((s: PatternState<State>) => {
  const send = add(s);
  return { [UI]: <main>
    <button onClick={() => send({ text: "apple" })}>Apple</button>
    <button onClick={() => send({ text: "berry" })}>Berry</button>
    {listWithSkip(s.reviews).map((review) => <p>{review.text}</p>)}
  </main> };
});"#;

#[tokio::test]
async fn a_page_that_reconnects_receives_only_what_its_person_can_read() {
    // The first page and the last one belong to the same person.
    let mut app = Harness::install(compile(REVIEWS), &[1, 2, 1]).await;
    press(&mut app, 0, "Apple").await;
    app.disconnect(0).await;
    press(&mut app, 1, "Berry").await;
    press(&mut app, 2, "Apple").await;
    press(&mut app, 1, "Berry").await;
    let answer = app.reconnect(0).await;
    assert!(!carries(&answer, "berry"), "{answer:?}");
    assert_eq!(texts(app.view(0), "p"), ["apple", "apple"]);
    assert_eq!(texts(app.view(1), "p"), ["berry", "berry"]);
    app.shutdown().await;
}

/// A finished view with no visible rows does not prove that a list is empty.
#[tokio::test]
async fn a_count_waits_when_another_persons_review_is_hidden() {
    let source = REVIEWS
        .replace(
            "const add =",
            r#"const count = handler<void, State>((_, s) => {
            if (s.reviews.length === 0) throw new Error("Empty");
        });
        const add ="#,
        )
        .replace(
            "<main>",
            r#"<main><button onClick={count(s)}>Count</button>"#,
        );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    press(&mut app, 1, "Berry").await;
    assert_eq!(texts(app.view(1), "p"), ["berry"]);
    assert!(texts(app.view(0), "p").is_empty());
    let count = app.submit(0, click("Count"));
    assert!(count.event.is_some());
    assert!(!count.predicted.refused);
    assert!(texts(&count.predicted, "p").is_empty());
    app.settle(count).await;
    assert!(texts(app.view(0), "p").is_empty());
    app.shutdown().await;
}
