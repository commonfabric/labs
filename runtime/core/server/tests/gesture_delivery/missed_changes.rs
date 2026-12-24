//! What a page shows after it missed a change while it had no connection
//! (SERVER-18).

use super::*;

const PAGE: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
interface Line { note?: string; done: Default<boolean, false> }
interface State { DECLARE }
const Label = pattern((s: PatternState<{ text: string }>) => ({ [UI]: <i>{s.text}</i> }));
const start = handler<void, State>((_, s) => { START });
const set = handler<void, State>((_, s) => { SET });
const clear = handler<void, State>((_, s) => { CLEAR });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <p>SHOW</p>
  <button onClick={start(s)}>Start</button>
  <button onClick={set(s)}>Set</button>
  <button onClick={clear(s)}>Clear</button>
</main> }));"#;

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
const LINE: &str = "s.lines.push({ done: false });";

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
        let source = PAGE
            .replace("DECLARE", self.declare)
            .replace("SCOPE", scope)
            .replace("START", start)
            .replace("SET", self.set)
            .replace("CLEAR", self.clear)
            .replace("SHOW", self.show);
        compile(&source)
    }
}

async fn press(app: &mut Harness, viewer: usize, button: &str) {
    let pressed = app.fire(viewer, click(button)).await;
    let committed = matches!(pressed.outcome, Some(Outcome::Committed { .. }));
    assert!(committed, "{button}: {:?}", pressed.outcome);
}

/// Changes each field twice while the first page has no connection. Checks that
/// the page shows the change afterwards, and that it received nothing else.
async fn shows_what_it_missed(scope: &str, viewers: [u8; 2]) {
    let mut wrong = Vec::new();
    for field in &FIELDS {
        let mut app = Harness::install(field.page(scope), &viewers).await;
        press(&mut app, 1, "Start").await;
        for (button, expected) in [("Set", field.shown_set), ("Clear", field.shown_clear)] {
            app.disconnect(0).await;
            press(&mut app, 1, button).await;
            assert_eq!(app.view(1).one("p").text, expected);
            let only_changes = app.reconnect(0).await;
            let shown = &app.view(0).one("p").text;
            if shown != expected || !only_changes {
                wrong.push(format!(
                    "{} {} {button}: shows {shown}, only changes: {only_changes}",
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
    shows_what_it_missed("PerSpace", [1, 2]).await;
}

/// The two pages belong to one person.
#[tokio::test]
async fn a_page_that_reconnects_shows_the_personal_values_that_changed() {
    shows_what_it_missed("PerUser", [1, 1]).await;
}

#[tokio::test]
async fn a_page_that_reconnects_shows_what_changed_in_an_instance_on_it() {
    let mut app = mounted_members().await;
    for shown in ["Pinned", "Note"] {
        app.disconnect(0).await;
        press(&mut app, 1, "Note").await;
        app.reconnect(0).await;
        for viewer in 0..2 {
            let text = format!("{shown}NotePollPoll");
            assert_eq!(app.view(viewer).one("nav").text, text, "viewer {viewer}");
        }
    }
    app.shutdown().await;
}
