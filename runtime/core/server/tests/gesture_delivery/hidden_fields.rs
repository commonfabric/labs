//! A row with a field that only its owner may read, handed as a whole to a pattern
//! that the page draws.

use super::*;
use commonfabric_core_server::protocol::{FirstMessage, Positions};
use commonfabric_core_store::schema::outcome::Disposition;

/// `FIELD` is the owner's field. `FIRST` and `SECOND` are values of it.
const PAGE: &str = r#"
import {
  type Confidential, type Default, generateText, handler, pattern, type PatternState,
  type PerSpace, type RequiresIntegrity, UI, type Verb,
} from "@commonfabric/pattern-language";
type Secret = Confidential<string, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }]>;
interface Note { text: string; FIELD }
interface State { notes: PerSpace<Default<Note[], []>>; count: PerSpace<Default<number, 0>> }
const add = handler<void, State>((_, s) => { s.notes.push({ text: "text", hint: FIRST }); });
const write = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) first.text = "changed";
});
const hide = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) first.hint = SECOND;
});
const look = handler<{ note: Note }, State>(({ note }, s) => {
  s.count = s.count + (note.text === "changed" ? 1 : 10);
});
const peek = handler<{ note: Note }, State>(({ note }) => { PEEK });
interface Drawn { note: Note; look: Verb<{ note: Note }>; peek: Verb<{ note: Note }> }
const Line = pattern((s: PatternState<{ note: Note }>) => ({ [UI]: <b>{s.note.text}</b> }));
const Outer = pattern((s: PatternState<{ note: Note }>) => ({ [UI]: <p><Line note={s.note} /></p> }));
const Buttons = pattern((s: PatternState<Drawn>) => ({ [UI]: <div>
  <button onClick={() => s.look({ note: s.note })}>Look</button>
  <button onClick={() => s.peek({ note: s.note })}>Peek</button>
</div> }));
const Hint = pattern((s: PatternState<{ note: Note }>) => ({ [UI]: <i>SHOWN</i> }));
const Mixed = pattern((s: PatternState<{ note: Note }>) => ({ [UI]: <i>{s.note.text}{SHOWN !== "" && <h6>set</h6>}</i> }));
export default pattern((s: PatternState<State>) => { const looks = look(s); const peeks = peek(s); return { [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={write(s)}>Write</button>
  <button onClick={hide(s)}>Hide</button><em>{s.count}</em>
  {s.notes.map((note) => <section>BODY</section>)}ANSWER
</main> }; });"#;

/// The declared field, a value of it, and what a pattern shows of it.
const FIELDS: [(&str, &str, &str); 3] = [
    ("hint: Secret", r#""secret 1""#, "s.note.hint"),
    ("hint?: Secret", r#""secret 1""#, r#"s.note.hint ?? "none""#),
    (
        "hint: Secret[]",
        r#"["secret 1"]"#,
        r#"s.note.hint.join(" ")"#,
    ),
];

const LOST: &str = "This page does not exist, or you cannot open it.";

/// The same page, served by the engine and by the directory.
fn pages((field, hint, shown): (&str, &str, &str), body: &str) -> [CompiledPlan; 2] {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let mut page = PAGE.to_string();
    for name in ["Outer", "Line", "Buttons", "Hint", "Mixed"] {
        let used = body.contains(&format!("<{name}")) || name == "Line" && body.contains("<Outer");
        if !used {
            let from = page.find(&format!("const {name} =")).unwrap();
            let len = page[from..].find("}));\n").unwrap() + 5;
            page.replace_range(from..from + len, "");
        }
    }
    let page = page
        .replace("BODY", body)
        .replace("FIELD", field)
        .replace("FIRST", hint)
        .replace(
            "SECOND",
            &match hint {
                "undefined" => r#""another secret""#.into(),
                hint => hint.replace("secret 1", "another secret"),
            },
        )
        .replace("<i>SHOWN", "<i>{SHOWN}")
        .replace("SHOWN", &format!("({shown})"))
        .replace(
            "PEEK",
            if field == "hint: Secret" {
                "note.hint = `${note.hint}!`;"
            } else {
                ""
            },
        )
        .replace("OWNER", &owner);
    let answer = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;
    ["", answer].map(|answer| compile(&page.replace("ANSWER", answer)))
}

async fn fire(app: &mut Harness, person: usize, step: &str) {
    let answer = app.fire(person, click(step)).await;
    let done = matches!(answer.outcome, Some(Outcome::Committed { .. }));
    assert!(done, "{step}: {:?}", answer.outcome);
}

/// The page as a new session of the second person gets it. Positions and
/// identifiers differ between sessions.
async fn sent(app: &Harness) -> FirstMessage {
    let mut first = app.first(3).await;
    first.positions = Positions::default();
    first.dictionaries.identifiers.fill(0);
    first
}

/// The second person gets the rest of the row, while the page is open and in a new
/// session. The row they get is the same for each value of the owner's field, and
/// for none.
#[tokio::test]
async fn a_drawn_pattern_shows_what_a_person_may_read_of_a_row() {
    let absent = (FIELDS[1].0, "undefined", FIELDS[1].2);
    for field in FIELDS.into_iter().chain([absent]) {
        for body in ["<Line note={note} />", "<Outer note={note} />"] {
            for plan in pages(field, body) {
                let mut app = Harness::everyone_writes(plan, &[1, 3]).await;
                for (step, text) in [("Add", "text"), ("Write", "changed")] {
                    fire(&mut app, 0, step).await;
                    for person in [0, 1] {
                        assert_eq!(texts(app.view(person), "b"), [text], "{field:?} {body}");
                    }
                }
                let before = sent(&app).await;
                fire(&mut app, 0, "Hide").await;
                assert_eq!(sent(&app).await, before, "{field:?} {body}");
                assert!(!app.received(1, "secret"), "{field:?} {body}");
                for (signer, own) in [(1, true), (3, false)] {
                    let got = app.receives(signer, "secret").await;
                    assert_eq!(got, own, "{field:?} {body}");
                }
                for person in [0, 1] {
                    app.reload(person).await;
                    assert_eq!(
                        texts(app.view(person), "b"),
                        ["changed"],
                        "{field:?} {body}"
                    );
                }
                app.shutdown().await;
            }
        }
    }
}

/// A pattern that reads the field loses its place, and the one beside it does not.
/// An optional value is not shown as absent.
#[tokio::test]
async fn a_drawn_pattern_that_reads_a_withheld_field_is_left_out_alone() {
    for field in FIELDS {
        for reads in ["Hint", "Mixed"] {
            let body = format!("<Line note={{note}} /><{reads} note={{note}} />");
            for plan in pages(field, &body) {
                let mut app = Harness::everyone_writes(plan, &[1, 3]).await;
                fire(&mut app, 0, "Add").await;
                let owner = if reads == "Hint" {
                    "secret 1"
                } else {
                    "textset"
                };
                for _ in 0..2 {
                    assert_eq!(texts(app.view(0), "i"), [owner], "{field:?} {reads}");
                    assert_eq!(texts(app.view(1), "b"), ["text"], "{field:?} {reads}");
                    assert!(texts(app.view(1), "i").is_empty(), "{field:?} {reads}");
                    let place = texts(app.view(1), "section");
                    assert_eq!(place, [format!("text{LOST}")], "{field:?} {reads}");
                    app.reload(1).await;
                }
                app.shutdown().await;
            }
        }
    }
}

/// A drawn pattern passes the row to handlers of the page. They answer as they do
/// for the page's own buttons: the person can use the one that does not read the
/// field, and the other one changes nothing for them.
#[tokio::test]
async fn a_row_with_a_withheld_field_can_be_passed_to_a_handler() {
    const DRAWN: &str = "<Buttons note={note} look={looks} peek={peeks} />";
    const DIRECT: &str = "<div><button onClick={() => looks({ note })}>Look</button>\
        <button onClick={() => peeks({ note })}>Peek</button></div>";
    for buttons in [DRAWN, DIRECT] {
        let body = format!("{buttons}<Hint note={{note}} />");
        for plan in pages(FIELDS[0], &body) {
            let mut app = Harness::everyone_writes(plan, &[1, 3]).await;
            fire(&mut app, 0, "Add").await;
            fire(&mut app, 1, "Look").await;
            let answer = app.fire(1, click("Peek")).await.outcome;
            let Some(Outcome::Receipt(receipt)) = answer else {
                panic!("{buttons}: {answer:?}");
            };
            assert_eq!(receipt.disposition, Disposition::Undisclosed, "{buttons}");
            assert_eq!(texts(app.view(0), "i"), ["secret 1"], "{buttons}");
            fire(&mut app, 0, "Peek").await;
            assert_eq!(texts(app.view(0), "i"), ["secret 1!"], "{buttons}");
            fire(&mut app, 1, "Look").await;
            for person in [0, 1] {
                assert_eq!(texts(app.view(person), "em"), ["20"], "{buttons}");
            }
            app.shutdown().await;
        }
    }
}

/// The owner may read every label here. The other field has no value, so it has no
/// evidence either.
#[tokio::test]
async fn a_drawn_pattern_shows_a_row_without_the_evidence_of_a_field() {
    let (field, hint, shown) = FIELDS[0];
    let field = format!("{field}; by?: RequiresIntegrity<string, [\"X\"]>");
    let body = "<Line note={note} /><Hint note={note} />";
    for plan in pages((&field, hint, shown), body) {
        let mut app = Harness::everyone_writes(plan, &[1, 3]).await;
        fire(&mut app, 0, "Add").await;
        for (person, hint) in [(0, &["secret 1"][..]), (1, &[])] {
            app.reload(person).await;
            assert_eq!(texts(app.view(person), "b"), ["text"]);
            assert_eq!(texts(app.view(person), "i"), hint);
        }
        app.shutdown().await;
    }
}
