//! Rows that a page hands to a pattern that it draws, from a list of one person
//! and from a field that names one row.

use super::*;
use commonfabric_core_server::protocol::{FirstMessage, Positions};

/// `LIST` declares the notes, and `BODY` shows them.
const PAGE: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, generateText, handler, pattern,
  type PatternState, type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Own<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface Note { text: string }
interface State { notes: LIST; chosen?: PerUser<Note> }
const write = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.notes.push({ text: detail.value });
});
const change = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) first.text = "changed";
});
const drop = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const choose = handler<void, State>((_, s) => { s.chosen = s.notes.at(0); });
const Line = pattern((s: PatternState<{ note: Note }>) => ({ [UI]: <b>{s.note.text}</b> }));
OUTER
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-input value="" oncf-input={write(s)} />
  <button onClick={change(s)}>Change</button><button onClick={drop(s)}>Drop</button>
  <button onClick={choose(s)}>Choose</button>
  BODYANSWER
</main> }));"#;

const OUTER: &str = r#"const Outer = pattern((s: PatternState<{ note: Note }>) => ({
  [UI]: <p><Line note={s.note} /></p>,
}));"#;

const SHARED: &str = "PerSpace<Default<Note[], []>>";
const OWN: [&str; 2] = [
    "PerUser<Default<Note[], []>>",
    "PerUser<Own<Default<Note[], []>>>",
];

/// The same page, served by the engine and by the directory.
fn pages(list: &str, body: &str) -> [CompiledPlan; 2] {
    let outer = if body.contains("<Outer") { OUTER } else { "" };
    let page = PAGE
        .replace("LIST", list)
        .replace("OUTER", outer)
        .replace("BODY", body);
    let answer = r#"<i>{generateText({ prompt: "" }).result ?? "idle"}</i>"#;
    ["", answer].map(|answer| compile(&page.replace("ANSWER", answer)))
}

async fn fire(app: &mut Harness, person: usize, step: &str) {
    let gesture = if ["Change", "Drop", "Choose"].contains(&step) {
        click(step)
    } else {
        on("cf-input", "cf-input", json!({ "value": step }))
    };
    let answer = app.fire(person, gesture).await;
    assert!(
        matches!(answer.outcome, Some(Outcome::Committed { .. })),
        "{step}: {:?}",
        answer.outcome
    );
}

/// All that a new session of the second person gets, but for the number of
/// commits of the space and the identifiers, which name the session. A row more
/// would make their list longer.
async fn sent(app: &Harness) -> FirstMessage {
    let mut first = app.first(2).await;
    first.positions = Positions::default();
    first.dictionaries.identifiers.fill(0);
    first
}

/// The rows come and go while the page is open, and nobody else gets anything of
/// them: no text, row, label or number.
#[tokio::test]
async fn a_drawn_pattern_shows_a_row_of_a_persons_own_list() {
    for list in OWN {
        for body in [
            "{s.notes.map((note) => <Line note={note} />)}",
            "{s.notes.map((note) => <Outer note={note} />)}",
            r#"{s.notes.filter((note) => note.text !== "").map((note) => <Line note={note} />)}"#,
        ] {
            for plan in pages(list, body) {
                let mut app = Harness::install(plan, &[1, 2]).await;
                let before = sent(&app).await;
                for (step, shown) in [
                    ("one", &["one"][..]),
                    ("two", &["one", "two"]),
                    ("Change", &["changed", "two"]),
                    ("Drop", &["two"]),
                ] {
                    fire(&mut app, 0, step).await;
                    assert_eq!(texts(app.view(0), "b"), shown, "{list} {body} {step}");
                    assert!(texts(app.view(1), "b").is_empty(), "{list} {body} {step}");
                    assert_eq!(sent(&app).await, before, "{list} {body} {step}");
                }
                fire(&mut app, 1, "theirs").await;
                app.reload(0).await;
                app.reload(1).await;
                assert_eq!(texts(app.view(0), "b"), ["two"], "{list} {body}");
                assert_eq!(texts(app.view(1), "b"), ["theirs"], "{list} {body}");
                app.shutdown().await;
            }
        }
    }
}

/// The page itself reads only which row the field names, and the pattern that it
/// draws reads the row.
#[tokio::test]
async fn a_drawn_pattern_shows_the_row_that_a_field_names() {
    for list in [SHARED, OWN[0]] {
        for drawn in ["Line", "Outer"] {
            let body = format!("{{s.chosen !== undefined && <{drawn} note={{s.chosen}} />}}");
            for plan in pages(list, &body) {
                let mut app = Harness::install(plan, &[1, 2]).await;
                for (step, shown) in [
                    ("one", &[][..]),
                    ("Choose", &["one"]),
                    ("Change", &["changed"]),
                    ("two", &["changed"]),
                ] {
                    fire(&mut app, 0, step).await;
                    assert_eq!(texts(app.view(0), "b"), shown, "{list} {body} {step}");
                    assert!(texts(app.view(1), "b").is_empty(), "{list} {body} {step}");
                }
                app.reload(0).await;
                assert_eq!(texts(app.view(0), "b"), ["changed"], "{list} {body}");
                app.shutdown().await;
            }
        }
    }
}

/// A row that a page hands to a pattern is no row more in a list, neither in one that
/// the pattern gets beside it nor in one of the page.
#[tokio::test]
async fn a_row_that_a_field_names_extends_no_list() {
    let both = r#"const Both = pattern((k: PatternState<{ note: Note; notes: LIST }>) => ({
  [UI]: <p><Line note={k.note} /><h2>{k.notes.length}</h2>{k.notesSHOWN.map((note) => <i>{note.text}</i>)}</p>,
}));"#;
    for (list, handed) in [(SHARED, "PerSpace<Note[]>"), (OWN[0], "PerUser<Note[]>")] {
        for window in [".slice(-1)", r#".filter((note) => note.text !== "one")"#] {
            let shown =
                |rows: &str, body: &str| format!("{{s.chosen !== undefined && {body}}}{rows}");
            for (kid, body) in [
                // The server draws a pattern that gets a list.
                (
                    both.replace("LIST", handed).replace("SHOWN", window),
                    shown("", "<Both note={s.chosen} notes={s.notes} />"),
                ),
                (
                    String::new(),
                    shown(
                        &format!(
                            "<h2>{{s.notes.length}}</h2>{{s.notes{window}.map((note) => <i>{{note.text}}</i>)}}"
                        ),
                        "<Line note={s.chosen} />",
                    ),
                ),
            ] {
                let page = PAGE
                    .replace("LIST", list)
                    .replace("OUTER", &kid)
                    .replace("BODY", &body);
                for answer in [
                    "",
                    r#"<em>{generateText({ prompt: "" }).result ?? "idle"}</em>"#,
                ] {
                    let plan = compile(&page.replace("ANSWER", answer));
                    let mut app = Harness::install(plan, &[1]).await;
                    for step in ["one", "Choose", "two"] {
                        fire(&mut app, 0, step).await;
                    }
                    for _ in 0..2 {
                        let view = app.view(0);
                        assert_eq!(texts(view, "b"), ["one"], "{list} {body} {window}");
                        assert_eq!(texts(view, "h2"), ["2"], "{list} {body} {window}");
                        assert_eq!(texts(view, "i"), ["two"], "{list} {body} {window}");
                        app.reload(0).await;
                    }
                    app.shutdown().await;
                }
            }
        }
    }
}
