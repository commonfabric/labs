//! Handlers that read a list of the tab and write stored values (CLIENT-53).

use super::*;
use commonfabric_core_identity::Scope;

/// `HANDLERS` declares `act`. The first engine serves a page by itself, and the
/// directory serves a page that shows an answer.
const LINES: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, generateText, handler, members, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
type Mine<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface Line { text: string; done: Default<boolean, false> }
interface State {
  count: Default<number, 0>;
  saved: Default<string, "">;
  note: PerSession<Default<string, "none">>;
  chosen?: PerSession<Line>;
  lines: LIST;
}
const write = handler<void, State>((_, s) => {
  s.lines.push({ text: "abc".slice(s.lines.length, s.lines.length + 1) });
});
const typed = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  if (detail.value !== "") s.lines.push({ text: detail.value });
});
const both = handler<void, State>((_, s) => {
  s.count = 1;
  s.lines.push({ text: "both" });
});
const finish = handler<void, State>((_, s) => {
  for (const line of s.lines) if (line.text !== "b") line.done = true;
});
const choose = handler<void, State>((_, s) => { s.chosen = s.lines.at(1); });
const drop = handler<void, State>((_, s) => {
  const first = s.lines.at(0);
  if (first !== undefined) s.lines.remove(first);
});
const fill = handler<void, State>((_, s) => {
  for (const text of ["1", "2", "3", "4", "5", "6", "7", "8"]) {
    s.lines.push({ text: text.repeat(10000) });
  }
});
const act = handler<void, State>((_, s) => { ACT });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-input value="" oncf-input={typed(s)} /><button onClick={write(s)}>Write</button><button onClick={both(s)}>Both</button>
  <button onClick={finish(s)}>Finish</button><button onClick={choose(s)}>Choose</button>
  <button onClick={drop(s)}>Drop</button><button onClick={fill(s)}>Fill</button>
  <button onClick={act(s)}>Act</button>
  <p>{s.count}</p><p>{s.saved}</p><i>{s.note}</i>ANSWER
</main> }));"#;

const LIST: &str = "PerSession<Default<Line[], []>>";

/// The same page, served by the engine and by the directory.
fn pages(list: &str, act: &str) -> [String; 2] {
    let page = LINES.replace("LIST", list).replace("ACT", act);
    let answer = r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#;
    ["", answer].map(|answer| page.replace("ANSWER", answer))
}

#[track_caller]
fn committed(answer: &Delivery) {
    let outcome = &answer.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{outcome:?}"
    );
}

/// Presses `names` on the first page, whose person has another tab, and returns
/// what both show.
async fn press(source: &str, names: &[&str]) -> Harness {
    let mut app = Harness::install(compile(source), &[1, 1]).await;
    for name in names {
        let answer = app.fire(0, click(name)).await;
        if *name == "Act" {
            committed(&answer);
        }
    }
    app
}

#[tokio::test]
async fn a_handler_stores_what_it_reads_from_a_list_of_the_tab() {
    let write = ["Write", "Write", "Write", "Finish", "Choose"];
    for (act, count, saved) in [
        ("s.count = s.lines.length;", "3", ""),
        (
            "s.count = s.lines.filter((line) => line.done).length;",
            "2",
            "",
        ),
        ("s.saved = s.lines.at(-1)?.text ?? \"no line\";", "0", "c"),
        (
            "let all = \"\"; for (const line of s.lines) all = all + line.text; s.saved = all;",
            "0",
            "abc",
        ),
        ("s.saved = s.chosen?.text ?? \"no line\";", "0", "b"),
        (
            "if (s.lines.some((line) => line.text === \"b\")) s.count = 1;",
            "1",
            "",
        ),
    ] {
        for page in pages(LIST, act) {
            let mut app = press(&page, &[&write[..], &["Act"]].concat()).await;
            for tab in 0..2 {
                assert_eq!(texts(app.view(tab), "p"), [count, saved], "{act}");
            }
            // The other tab has no lines, and says so.
            committed(&app.fire(1, click("Act")).await);
            let empty = if act.contains("no line") {
                "no line"
            } else {
                ""
            };
            let none = if act.contains("some") { "1" } else { "0" };
            assert_eq!(texts(app.view(0), "p"), [none, empty], "{act}");
            app.shutdown().await;
        }
    }
}

/// A later edit changes the list that the page shows. A press that waits for
/// the value of the note still sees the list as it was at the press.
#[tokio::test]
async fn a_waiting_press_reads_the_list_before_later_edits() {
    for page in pages(LIST, "s.saved = s.note; s.count = s.lines.length;") {
        let page = page.replace(
            "s.count = 1;\n  s.lines.push({ text: \"both\" });",
            "s.note = s.count === 0 ? \"first\" : \"next\"; s.count = s.count + 1;",
        );
        let mut app = press(&page, &["Write"]).await;
        let first = app.submit(0, click("Both"));
        let saved = app.submit(0, click("Act"));
        assert!(saved.event.is_none());
        assert!(app.submit(0, click("Drop")).event.is_none());
        committed(&app.settle(first).await);
        committed(&app.settle(saved).await);
        assert_eq!(texts(app.view(1), "p"), ["1", "first"]);
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["0", "first"]);
        app.shutdown().await;

        // Typing goes out at once. Its prediction is still pending when
        // the first answer lets the press through.
        let page = page.replace(
            "if (detail.value",
            "s.saved = detail.value; if (detail.value",
        );
        let mut app = press(&page, &["Write"]).await;
        let first = app.submit(0, click("Both"));
        let saved = app.submit(0, click("Act"));
        assert!(saved.event.is_none());
        let typed = app.submit(0, edit("later"));
        assert!(typed.event.is_some());
        committed(&app.settle(first).await);
        committed(&app.settle(saved).await);
        assert_eq!(texts(app.view(1), "p"), ["1", "first"]);
        committed(&app.settle(typed).await);
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["2", "first"]);
        app.shutdown().await;
    }
}

/// The server's run decides the values that the tab gets, so it has to know the
/// list, and what the handler changes in the list stays in the tab.
#[tokio::test]
async fn a_handler_changes_the_list_and_stored_values_together() {
    let act = "const first = s.lines.at(0); if (first !== undefined) s.lines.remove(first); \
               s.count = s.lines.length; s.note = `${s.lines.length} left`;";
    for page in pages(LIST, act) {
        let mut app = press(&page, &["Write", "Write", "Write", "Act"]).await;
        assert_eq!(texts(app.view(0), "p"), ["2", ""]);
        assert_eq!(app.view(0).one("i").text, "2 left");
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(0), "p"), ["1", ""]);
        assert_eq!(app.view(0).one("i").text, "1 left");
        assert_eq!(app.view(1).one("i").text, "none");
        app.shutdown().await;
    }
}

/// The space does not keep the change of the line, and both tabs still get what
/// it stores then and later.
#[tokio::test]
async fn a_handler_changes_a_line_and_a_stored_value() {
    let act = "for (const line of s.lines) line.done = true; s.count = s.count + 1;";
    for page in pages(LIST, act) {
        let mut app = press(&page, &["Write", "Act", "Act"]).await;
        assert_eq!(texts(app.view(0), "p"), ["2", ""]);
        assert_eq!(texts(app.view(1), "p"), ["2", ""]);
        committed(&app.fire(1, click("Act")).await);
        assert_eq!(texts(app.view(0), "p"), ["3", ""]);
        app.shutdown().await;
    }
}

/// The labels of what a person typed name the author, and restrict no reader.
#[tokio::test]
async fn a_handler_reads_a_line_that_the_person_typed() {
    for page in pages(
        LIST,
        "s.count = s.lines.length; s.saved = s.lines.at(0)?.text ?? \"\";",
    ) {
        let mut app = Harness::install(compile(&page), &[1, 2]).await;
        app.fire(0, edit("Rolls")).await;
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["1", "Rolls"]);
        app.shutdown().await;
    }
}

/// The space does not have the line, so no stored field can refer to it.
#[tokio::test]
async fn a_stored_field_takes_no_line_of_the_tab() {
    for page in pages(LIST, "s.kept = s.lines.at(0); s.count = 5;") {
        let page = page.replace("interface State {", "interface State {\n  kept?: Line;");
        let mut app = Harness::install(compile(&page), &[1, 2]).await;
        app.fire(0, click("Write")).await;
        let answer = app.fire(0, click("Act")).await;
        assert!(
            matches!(answer.outcome, Some(Outcome::Refused { .. })),
            "{:?}",
            answer.outcome
        );
        assert_eq!(texts(app.view(1), "p"), ["0", ""]);
        app.shutdown().await;
    }
}

/// The page does not hold the stored fields that these handlers write. It
/// repeats what a committed handler did to its list.
#[tokio::test]
async fn a_handler_that_stores_a_value_adds_a_line() {
    for page in pages(LIST, "s.count = 10 + s.lines.length;") {
        let app = press(&page, &["Write", "Both", "Act"]).await;
        assert_eq!(texts(app.view(0), "p"), ["12", ""]);
        app.shutdown().await;
    }
}

/// A page that the directory serves lacks the stored fields and the members. It
/// takes the line from the answer.
#[tokio::test]
async fn a_page_gets_a_line_that_depends_on_the_space() {
    let act = "s.saved = s.lines.at(-1)?.text ?? \"no line\";";
    for (line, made) in [
        ("`${s.saved}!`", "!"),
        ("`${members().length} people`", "1 people"),
    ] {
        for page in pages(LIST, act) {
            let page = page.replace("\"both\"", line);
            let app = press(&page, &["Both", "Act"]).await;
            assert_eq!(texts(app.view(0), "p"), ["1", made], "{line}");
            app.shutdown().await;
        }
    }
}

/// The page does not hold the stored fields that decide what happens to its
/// lines. It does the same as the server, and a later press can name each line.
#[tokio::test]
async fn a_page_follows_what_the_server_did_to_its_lines() {
    let edit = "if (s.count === 1) { \
                  const [x, y, z] = [s.lines.at(0), s.lines.at(1), s.lines.at(2)]; \
                  if (x !== undefined && y !== undefined && z !== undefined) { \
                    x.text = `${s.count}`; s.lines.moveAfter(x, z); s.lines.remove(y); } \
                } \
                if (s.count > 1) { \
                  const last = s.chosen; if (last !== undefined) s.lines.remove(last); \
                  s.chosen = undefined; \
                } else { \
                  const more = s.count === 0 ? [\"x\", \"y\", \"z\"] : [\"new\"]; \
                  for (const text of more) s.lines.push({ text }); \
                  s.chosen = s.lines.at(-1); s.count = s.count + 1; }";
    let act = "let all = \"\"; for (const line of s.lines) all = `${all}/${line.text}`; \
               s.saved = `${all} ${s.chosen?.text ?? \"none\"}`;";
    for page in pages(LIST, act) {
        let page = page.replace("s.count = 1;\n  s.lines.push({ text: \"both\" });", edit);
        assert!(page.contains("moveAfter(x, z)"));
        let mut app = press(&page, &["Both", "Act"]).await;
        assert_eq!(texts(app.view(0), "p"), ["1", "/x/y/z z"]);
        committed(&app.fire(0, click("Both")).await);
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(0), "p"), ["2", "/z/1/new new"]);
        app.fire(0, click("Both")).await;
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(0), "p"), ["2", "/z/1 none"]);
        app.shutdown().await;
    }
}

/// The page stores the count. Its child shows the mode beside the list. The
/// second press needs the reference to the line the first press added.
#[tokio::test]
async fn an_embedded_pattern_shows_the_mode_beside_a_new_line() {
    let source = r#"
import { type Default, generateText, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Line { text: string; number: number }
interface Card {
  count: Default<number, 0>;
  lines: PerSession<Default<Line[], []>>;
  chosen?: PerSession<Line>;
  mode: PerSession<Default<string, "read">>;
}
const edit = handler<void, Card>((_, s) => {
  const count = s.count + 1;
  s.count = count;
  const next = (s.chosen?.number ?? 0) + 1;
  for (const line of s.lines) s.lines.remove(line);
  s.lines.push({ text: `line ${next}`, number: count });
  s.chosen = s.lines.at(-1);
  s.mode = `edit ${count}`;
});
const CardView = pattern((s: PatternState<{mode: string}>) => ({
  [UI]: <section><p>{s.mode}</p></section>
}));
export default pattern((s: PatternState<Card>) => ({ [UI]: <main>
  <button onClick={edit(s)}>Edit</button>
  <CardView mode={s.mode} />{s.lines.map(line => <i>{line.text}</i>)}ANSWER
</main> }));"#;
    for answer in ["", r#"{generateText({ prompt: "" }).result ?? "idle"}"#] {
        let source = source.replace("ANSWER", answer);
        let plan = compile(&source);
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), &source, &plan);
        let mut app = Harness::start(dir, plan, &[1, 1]).await;
        for count in [1, 2] {
            committed(&app.fire(0, click("Edit")).await);
            assert_eq!(texts(app.view(0), "p"), [format!("edit {count}")]);
            assert_eq!(texts(app.view(0), "i"), [format!("line {count}")]);
        }
        assert_eq!(texts(app.view(1), "p"), ["read"]);
        assert!(texts(app.view(1), "i").is_empty());
        app.shutdown().await;
    }
}

/// The new lines are too large for an answer. The field that names one of them
/// stays out with them, and the plain value beside it does not.
#[tokio::test]
async fn an_answer_without_the_lists_still_has_the_plain_values() {
    let act = "for (const text of [\"1\", \"2\", \"3\", \"4\", \"5\", \"6\", \"7\", \"8\"]) \
                 s.lines.push({ text: text.repeat(40000) }); \
               s.chosen = s.lines.at(-1); s.count = s.count + 1; s.note = `${s.count} filled`;";
    for page in pages(LIST, act) {
        let app = press(&page, &["Act"]).await;
        assert_eq!(app.view(0).one("i").text, "1 filled");
        assert_eq!(app.view(1).one("i").text, "none");
        app.shutdown().await;
    }
}

/// A press that the page cannot run itself, since it reads a stored field.
const SAVE: &str = "s.lines.push({ text: `${s.count}` }); \
                    s.count = s.count + 1; s.note = `${s.count} saved`;";

#[tokio::test]
async fn a_second_view_gets_its_own_answer() {
    for page in pages(LIST, SAVE) {
        let mut app = Harness::install(compile(&page), &[1]).await;
        app.press_in_second_view(0, click("Act")).await;
        assert_eq!(app.view(0).one("i").text, "1 saved");
        app.shutdown().await;
    }
}

/// The connection ends between the commit and its answer. The page asks for the
/// outcome and gets the values too (CLIENT-144), also if this answer gets lost.
#[tokio::test]
async fn a_tab_gets_the_values_of_a_lost_answer() {
    for page in pages(LIST, SAVE) {
        let page = page.replace(
            "<i>",
            "<section>{s.lines.map((line) => <em>{line.text}</em>)}</section><i>",
        );
        let mut app = Harness::install(compile(&page), &[1, 1]).await;
        let press = app.submit(0, click("Act"));
        app.lose_reply(&press).await;
        app.reconnect(0).await;
        assert!(app.ask(&press).await);
        assert!(!app.view(0).unreturned);
        assert_eq!(texts(app.view(0), "p"), ["1", ""]);
        assert_eq!(app.view(0).one("i").text, "1 saved");
        assert_eq!(texts(app.view(0), "em"), ["0"]);
        // The second answer changes nothing, and the values are not used twice.
        assert!(app.ask(&press).await);
        assert_eq!(texts(app.view(0), "em"), ["0"]);
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(app.view(0).one("i").text, "2 saved");
        assert_eq!(texts(app.view(0), "em"), ["0", "1"]);
        assert_eq!(app.view(1).one("i").text, "none");
        app.shutdown().await;
    }
}

/// The press changes only a list of the tab, and the values are gone.
#[tokio::test]
async fn a_tab_learns_that_a_change_of_its_list_is_gone() {
    for page in pages(
        LIST,
        "s.lines.push({ text: `${s.count}` }); s.count = s.count + 1;",
    ) {
        let mut app = Harness::install(compile(&page), &[2, 1]).await;
        let press = app.submit(1, click("Act"));
        app.miss_reply(&press).await;
        let offline = app.go_offline().await;
        let mut app = app.restart(compile(&page), &[2]).await;
        app.come_back(offline).await;
        assert!(!app.ask(&press).await);
        assert!(app.view(1).unreturned);
        app.shutdown().await;
    }
}

/// Another device of the same person asks for the event, and gets the outcome
/// only.
#[tokio::test]
async fn the_values_of_a_lost_answer_stay_with_their_session() {
    for page in pages(LIST, SAVE) {
        let mut app = Harness::with_home(compile(&page), &[1, 1]).await;
        app.delegate(1, Scope::ALL);
        app.reconnect(1).await;
        let press = app.submit(0, click("Act"));
        app.miss_reply(&press).await;
        assert!(!app.ask_from(1, &press).await);
        assert_eq!(app.view(1).one("i").text, "none");
        assert!(app.ask(&press).await);
        assert_eq!(app.view(0).one("i").text, "1 saved");
        app.shutdown().await;
    }
}

/// Recovery can keep the socket. A new image already contains the increment.
#[tokio::test]
async fn a_gap_does_not_count_a_press_again() {
    // A directory view still has the controls of this same connection.
    // The engine builds a fresh image from the stored rows.
    for (page, note) in pages(LIST, SAVE).into_iter().zip(["none", "1 saved"]) {
        for catch_up in [false, true] {
            let mut app = Harness::install(compile(&page), &[1]).await;
            let press = app.submit(0, click("Act"));
            app.gap_before_receipt(&press, catch_up).await;
            assert!(app.view(0).unreturned);
            assert_eq!(texts(app.view(0), "p"), ["1", ""]);
            assert_eq!(app.view(0).one("i").text, note);
            app.shutdown().await;
        }
    }
}

/// A restarted server has only the outcome. The page keeps what it had and
/// learns that the press was saved.
#[tokio::test]
async fn a_tab_learns_that_the_values_of_a_lost_answer_are_gone() {
    for page in pages(LIST, SAVE) {
        let mut app = Harness::install(compile(&page), &[2, 1]).await;
        let press = app.submit(1, click("Act"));
        app.miss_reply(&press).await;
        let offline = app.go_offline().await;
        let mut app = app.restart(compile(&page), &[2]).await;
        app.come_back(offline).await;
        assert!(!app.ask(&press).await);
        assert!(app.view(1).unreturned);
        assert_eq!(texts(app.view(1), "p"), ["1", ""]);
        assert_eq!(app.view(1).one("i").text, "none");
        // The next press runs once and brings its own values.
        committed(&app.fire(1, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["2", ""]);
        assert_eq!(app.view(1).one("i").text, "2 saved");
        app.shutdown().await;
    }
}

/// The press reads no stored value, but only the server knows its time or draw.
#[tokio::test]
async fn a_tab_cannot_supply_the_server_clock_or_draw_of_a_lost_answer() {
    for value in ["Date.now()", "ctx.random()"] {
        let act = format!("s.count = 1; s.note = String({value});");
        for page in pages(LIST, &act) {
            let page = page.replace(
                "const act = handler<void, State>((_, s)",
                "const act = handler<void, State>((_, s, ctx)",
            );
            let mut app = Harness::install(compile(&page), &[2, 1]).await;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis();
            let press = app.submit_at(1, click("Act"), now as f64 - 3_000.);
            app.miss_reply(&press).await;
            let offline = app.go_offline().await;
            let mut app = app.restart(compile(&page), &[2]).await;
            app.come_back(offline).await;
            assert!(!app.ask(&press).await);
            assert!(app.view(1).unreturned);
            assert_eq!(texts(app.view(1), "p"), ["1", ""]);
            assert_eq!(app.view(1).one("i").text, "none");
            app.shutdown().await;
        }
    }
}

/// The same page reconnects without the ability to read list changes.
#[tokio::test]
async fn the_values_of_a_lost_answer_need_the_right_to_its_list_changes() {
    for page in pages(LIST, SAVE) {
        let mut app = Harness::install(compile(&page), &[1]).await;
        let press = app.submit(0, click("Act"));
        app.miss_reply(&press).await;
        app.reconnect_without_lists(0).await;
        assert!(!app.ask(&press).await);
        assert!(app.view(0).unreturned);
        assert_eq!(app.view(0).one("i").text, "none");
        app.shutdown().await;
    }
}

/// An older page does not understand changes of its lists. Its own run could
/// make another line than the server's run made if it lacks the stored fields or
/// the members. It then makes none. The engine sends both.
#[tokio::test]
async fn a_page_keeps_no_line_that_depends_on_the_space() {
    let act = "s.saved = s.lines.at(-1)?.text ?? \"no line\";";
    for (line, engine) in [
        ("`${s.saved}!`", "!"),
        ("`${members().length} people`", "1 people"),
    ] {
        for (page, kept) in pages(LIST, act).iter().zip([engine, "no line"]) {
            let page = page.replace("\"both\"", line);
            let mut app = press(&page, &[]).await;
            app.reopen_older().await;
            app.fire(0, click("Both")).await;
            committed(&app.fire(0, click("Act")).await);
            assert_eq!(texts(app.view(0), "p"), ["1", kept], "{line}");
            app.shutdown().await;
        }
    }
}

/// The list accepts a private text, and its declaration does not say who may
/// read it. `ADD` is what the press does with it.
const PRIVATE: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, handler, type MaxConfidentiality, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
type Me = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
interface Line { text: string }
interface State {
  secret: PerUser<Confidential<Default<string, "">, readonly [Me]>>;
  lines: PerSession<MaxConfidentiality<Default<Line[], []>, readonly [Me]>>;
  log: PerUser<Confidential<Default<Line[], []>, readonly [Me]>>;
}
const type = handler<{ detail: { value: string } }, State>(({ detail }, s) => { s.secret = detail.value; });
const add = handler<void, State>((_, s) => { s.log.push({ text: "x" }); ADD });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-input value={s.secret} oncf-input={type(s)} /><button onClick={add(s)}>Add</button>
  {s.lines.map((line) => <b>{line.text}</b>)}
</main> }));"#;

/// The answer to a press does not repeat a text whose readers the list does not
/// declare. The page keeps the one that its own run put there.
#[tokio::test]
async fn a_private_text_stays_on_the_page_after_the_answer() {
    for (add, shown) in [
        ("s.lines.push({ text: s.secret });", "secret"),
        (
            "if (s.secret !== \"\") s.lines.push({ text: \"found\" });",
            "found",
        ),
    ] {
        let mut app = Harness::install(compile(&PRIVATE.replace("ADD", add)), &[2, 3]).await;
        let secret = on("cf-input", "cf-input", json!({ "value": "secret" }));
        committed(&app.fire(0, secret).await);
        for person in [0, 1] {
            committed(&app.fire(person, click("Add")).await);
            // The second press brings a new state of the page.
            assert_eq!(texts(app.view(0), "b"), [shown], "{person}");
            assert!(texts(app.view(1), "b").iter().all(String::is_empty));
        }
        app.shutdown().await;
    }
}

/// A page from before the update states no list, and a modified page can state
/// anything.
#[tokio::test]
async fn an_event_without_a_valid_list_changes_nothing() {
    let act = "s.count = s.lines.filter((line) => line.done).length + 1;";
    for page in pages(LIST, act) {
        let mut app = press(&page, &["Write", "Write"]).await;
        // The counts of the fields and the lists, then a relation, the count of
        // its rows, and two rows that begin with their identifiers.
        let sent = app.submit(0, click("Act")).event.unwrap().session_values;
        let row = (sent.len() - 16) / 2;
        let relation = sent[8..12].to_vec();
        let mut other = relation.clone();
        other[0] ^= 1;
        let fields = sent[48..].to_vec();
        for (name, at, bytes) in [
            ("another relation", 8, other),
            ("no rows", 12, vec![0; 4]),
            ("the same row twice", 16 + row, sent[16..48].to_vec()),
            ("a field that is not read", 52, vec![9, 0, 0, 0]),
            ("the same list twice", 4, vec![2, 0, 0, 0]),
            ("no list", 0, vec![]),
        ] {
            let mut press = app.submit(0, click("Act"));
            let values = &mut press.event.as_mut().unwrap().session_values;
            assert_eq!(
                (&values[8..12], &values[48..]),
                (&relation[..], &fields[..])
            );
            values[at..at + bytes.len()].copy_from_slice(&bytes);
            match name {
                "the same list twice" => values.extend(sent[8..].to_vec()),
                "no list" => values.truncate(4),
                _ => {}
            }
            let answer = app.settle(press).await;
            assert!(
                matches!(answer.outcome, Some(Outcome::Refused { .. })),
                "{name}: {:?}",
                answer.outcome
            );
            assert_eq!(texts(app.view(1), "p"), ["0", ""], "{name}");
        }
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["1", ""]);
        app.shutdown().await;
    }
}

/// The person removes a line while the server has not answered. The page repeats
/// the handler on the list that its event stated, and the line stays removed.
#[tokio::test]
async fn a_list_can_change_before_the_answer() {
    let act = "const first = s.lines.at(0); const last = s.lines.at(-1); \
               if (first !== undefined && last !== undefined) { \
                 first.done = true; s.lines.moveAfter(last, first); } \
               let all = \"\"; for (const line of s.lines) all = all + line.text; \
               s.saved = all; s.count = s.lines.filter((line) => line.done).length;";
    for page in pages(LIST, act) {
        let mut app = press(&page, &["Write", "Write", "Write"]).await;
        let act = app.submit(0, click("Act"));
        assert!(app.submit(0, click("Drop")).event.is_none());
        committed(&app.settle(act).await);
        assert_eq!(texts(app.view(1), "p"), ["1", "acb"]);
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(1), "p"), ["1", "bc"]);
        app.shutdown().await;
    }
}

/// The page sends values without their labels, so it keeps those that only one
/// person may read, and the server refuses to run without them.
#[tokio::test]
async fn a_private_line_is_not_stored_for_everybody() {
    for act in [
        "s.count = s.lines.length;",
        "s.saved = s.lines.at(0)?.text ?? \"no line\";",
    ] {
        for page in pages("PerSession<Mine<Default<Line[], []>>>", act) {
            let mut app = Harness::install(compile(&page), &[1, 2]).await;
            app.fire(0, click("Write")).await;
            let answer = app.fire(0, click("Act")).await;
            assert!(
                matches!(answer.outcome, Some(Outcome::Refused { .. })),
                "{act}: {:?}",
                answer.outcome
            );
            assert_eq!(texts(app.view(1), "p"), ["0", ""], "{act}");
            app.shutdown().await;
        }
    }
}

/// The directory takes at most 65,536 bytes in an event.
#[tokio::test]
async fn a_list_that_is_too_large_for_an_event_changes_nothing() {
    let act = "s.count = s.lines.filter((line) => line.text !== \"\").length;";
    let [engine, directory] = pages(LIST, act);
    let app = press(&engine, &["Fill", "Act"]).await;
    assert_eq!(texts(app.view(1), "p"), ["8", ""]);
    app.shutdown().await;

    let mut app = Harness::install(compile(&directory), &[1, 2]).await;
    app.fire(0, click("Fill")).await;
    let answer = app.fire(0, click("Act")).await;
    let Some(Outcome::Refused { reason, .. }) = &answer.outcome else {
        panic!("{:?}", answer.outcome);
    };
    assert_eq!(reason.class(), ReasonClass::Budget);
    assert!(app.view(0).refused);
    assert_eq!(texts(app.view(1), "p"), ["0", ""]);
    // Each line has 20,000 bytes.
    for _ in 0..6 {
        app.fire(0, click("Drop")).await;
    }
    committed(&app.fire(0, click("Act")).await);
    assert_eq!(texts(app.view(1), "p"), ["2", ""]);
    app.shutdown().await;
}

/// DATA-15: a line and a field of the tab name a note that another tab removes.
/// The page learns of it from the next press, and each later press goes on.
#[tokio::test]
async fn a_line_can_name_a_note_that_another_tab_removed() {
    let act = "s.count += s.lines.length; \
               s.saved = `${s.lines.at(0)?.note?.body ?? \"none\"}, ${s.marked?.body ?? \"none\"}`;";
    for page in pages(LIST, act) {
        let page = page
            .replace(
                "interface Line {",
                "interface Note { body: string }\ninterface Line { note?: Note;",
            )
            .replace(
                "interface State {",
                "interface State {\n  notes: Default<Note[], []>;\n  marked?: PerSession<Note>;",
            )
            .replace(
                "const act =",
                "const remember = handler<void, State>((_, s) => { s.notes.push({ body: \"Rolls\" }); });
const forget = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const link = handler<{ note: Note }, State>(({ note }, s) => {
  s.lines.push({ text: \"noted\", note });
  s.marked = note;
});
const act =",
            )
            .replace(
                "<button onClick={write(s)}>",
                "<button onClick={remember(s)}>Remember</button>\
                 <button onClick={forget(s)}>Forget</button>\
                 {s.notes.map((note) => <button onClick={() => linked({ note })}>Link</button>)}\
                 <strong>{s.marked === undefined ? \"none\" : s.marked.body}</strong>\
                 <button onClick={write(s)}>",
            )
            .replace(
                "=> ({ [UI]:",
                "=> { const linked = link(s); return { [UI]:",
            )
            .replace("</main> }));", "</main> }; });");
        let mut app = Harness::install(compile(&page), &[1, 1]).await;
        // A page cannot show the lines themselves yet.
        let shown = |app: &Harness| {
            let view = app.view(0);
            assert!(!view.refused);
            view.one("strong").text.clone()
        };
        committed(&app.fire(0, click("Remember")).await);
        // The press runs in the tab. It can ask the server for the views of
        // `marked`.
        app.fire(0, click("Link")).await;
        committed(&app.fire(0, click("Act")).await);
        assert_eq!(texts(app.view(0), "p"), ["1", "Rolls, Rolls"]);
        assert_eq!(shown(&app), "Rolls");

        // The last press told the server which note the tab names.
        committed(&app.fire(1, click("Forget")).await);
        assert_eq!(shown(&app), "none");
        for count in ["2", "3", "4"] {
            committed(&app.fire(0, click("Act")).await);
            assert_eq!(texts(app.view(0), "p"), [count, "none, none"]);
            assert_eq!(shown(&app), "none", "{count}");
            // The new connection was never sent the note that the tab names.
            app.reconnect(0).await;
        }
        app.shutdown().await;
    }
}

/// A modified page puts the note of another person into its line. Neither the
/// session nor its person was ever sent that note. The handler finds no note, as
/// if it was removed, so it can store no reference to it, and the answer does not
/// say whether there is such a note, or was one.
#[tokio::test]
async fn a_stated_line_names_no_note_of_another_person() {
    let act = "const note = s.lines.at(0)?.note; \
               s.kept = note; s.saved = note?.body ?? \"no note\";";
    for page in pages(LIST, act) {
        let page = page
            .replace(
                "interface Line {",
                "interface Note { body: string }\ninterface Line { note?: Note;",
            )
            .replace(
                "interface State {",
                "interface State {\n  notes: PerUser<Default<Note[], []>>;\n  kept?: PerUser<Note>;",
            )
            .replace(
                "const act =",
                "const remember = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.notes.push({ body: detail.value });
});
const forget = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const link = handler<{ note: Note }, State>(({ note }, s) => {
  s.lines.push({ text: \"noted\", note });
});
const act =",
            )
            .replace(
                "<button onClick={write(s)}>",
                "<cf-textarea value=\"\" oncf-input={remember(s)} />\
                 <button onClick={forget(s)}>Forget</button>\
                 <em>{s.kept === undefined ? \"none\" : \"kept\"}</em>\
                 {s.notes.map((note) => <button onClick={() => linked({ note })}>Link</button>)}\
                 <button onClick={write(s)}>",
            )
            .replace(
                "=> ({ [UI]:",
                "=> { const linked = link(s); return { [UI]:",
            )
            .replace("</main> }));", "</main> }; });");
        let compiled = compile(&page);
        let mut app = Harness::install(compiled.clone(), &[1, 2]).await;
        let mut presses = vec![];
        for (person, body) in [(0, "mine"), (1, "theirs")] {
            let note = on("cf-textarea", "cf-input", json!({ "value": body }));
            committed(&app.fire(person, note).await);
            assert!(app.fire(person, click("Link")).await.outcome.is_none());
            presses.push(app.submit(person, click("Act")));
        }
        // Each event states one line, which ends with the identifier of its note.
        let identifiers = presses.iter().map(|press| {
            let values = &press.event.as_ref().unwrap().session_values;
            <[u8; 32]>::try_from(&values[values.len() - 32..]).unwrap()
        });
        let [mine, theirs] = identifiers.collect::<Vec<_>>()[..] else {
            panic!("Expected two presses")
        };
        assert_ne!(mine, theirs);
        for (press, shown) in presses.into_iter().zip(["mine", "theirs"]) {
            committed(&app.settle(press).await);
            assert_eq!(texts(app.view(0), "p"), ["0", shown]);
        }

        // The page names in turn a note of somebody else and one that never
        // existed, so that every press names another note than the one before. The
        // first of these answers changes what the page shows. The other person
        // removes the note before the fifth press.
        let mut answers = vec![];
        let never = [7; 32];
        for (step, named) in [theirs, never, theirs, never, theirs, never]
            .iter()
            .enumerate()
        {
            if step == 4 {
                committed(&app.fire(1, click("Forget")).await);
            }
            let mut press = app.submit(0, click("Act"));
            let values = &mut press.event.as_mut().unwrap().session_values;
            let end = values.len() - 32;
            values[end..].copy_from_slice(named);
            let settled = app.settle(press).await;
            committed(&settled);
            assert_eq!(texts(app.view(1), "p"), ["0", "no note"]);
            assert_eq!(texts(app.view(0), "em"), ["none"]);
            let answer = settled.answer.unwrap();
            // An answer may repeat the identifier that the press named.
            let unnamed = |mut bytes: Vec<u8>| {
                while let Some(at) = bytes.windows(32).position(|bytes| bytes == named) {
                    bytes[at..at + 32].fill(0);
                }
                bytes
            };
            let deltas = answer.deltas.into_iter().map(|delta| unnamed(delta.delta));
            let deltas: Vec<Vec<u8>> = deltas.collect();
            let mut dictionaries = answer.dictionaries;
            if deltas.is_empty() {
                // An acknowledgment alone carries no page policy (VIEW-50).
                assert!(dictionaries.identifiers.is_empty());
            } else {
                // After the count, page number and two revisions comes the
                // clock in seconds, which can advance between presses.
                dictionaries.identifiers[24..32].fill(0);
                dictionaries.identifiers = unnamed(dictionaries.identifiers);
            }
            answers.push((settled.outcome, dictionaries, deltas));
        }
        // Every press raises the revisions of the rows that it writes. No other
        // byte differs between these answers.
        let steps = answers[1..].windows(2).map(|pair| {
            let [before, after] = pair else {
                unreachable!()
            };
            assert_eq!((&before.0, &before.1), (&after.0, &after.1));
            let lengths = |deltas: &[Vec<u8>]| deltas.iter().map(Vec::len).collect::<Vec<_>>();
            assert_eq!(lengths(&before.2), lengths(&after.2));
            let bytes = before.2.iter().flatten().zip(after.2.iter().flatten());
            bytes
                .map(|(before, after)| after.wrapping_sub(*before))
                .collect::<Vec<_>>()
        });
        let steps = steps.collect::<Vec<_>>();
        assert!(steps.windows(2).all(|pair| pair[0] == pair[1]), "{steps:?}");

        let own = format!("{}/PerUser", compiled.root);
        let rows = app.stored_rows(&compiled, &own).await;
        let mut kept = rows.iter().flat_map(|row| {
            let values = row.fields.values();
            values.filter_map(move |value| match value {
                commonfabric_core_store::schema::Value::Ref(id) => Some((row.owner, *id)),
                _ => None,
            })
        });
        assert!(kept.all(|(owner, id)| owner == installed::id(2) && id == theirs));
    }
}

/// The values that an event states come without a label. No handler can put a
/// value into a field of the tab whose declaration does not say who may read
/// it, and a list that depends on such a value stays in the browser.
/// `docs/plans/runtime-layers/02-space-label-and-writes.md` plans in change 5
/// that such a field stores the value together with its limits. The refusals
/// here end with that change, and an event then has to state the limits too.
/// The directory refuses to open a page with these fields.
#[tokio::test]
async fn a_tab_loses_no_reader_restriction_of_a_value() {
    let source = r#"
import { type AnyOf, type Confidential, type CurrentPrincipal, type Default, handler, type MaxConfidentiality, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
type Me = { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal };
type Pair = readonly [AnyOf<[Me, { type: "https://commonfabric.org/cfc/atom/User"; subject: "did:key:other" }]>];
interface Line { text: string }
interface State {
  secret: PerUser<Confidential<Default<string, "">, readonly [Me]>>;
  team: PerUser<Confidential<Default<string, "team">, Pair>>;
  plain: PerSession<Default<string, "-">>;
  wide: PerSession<MaxConfidentiality<Default<string, "-">, readonly [Me]>>;
  pair: PerSession<Confidential<Default<string, "-">, Pair>>;
  box?: PerSession<MaxConfidentiality<{ words: string; n: number }, readonly [Me]>>;
  lines: PerSession<MaxConfidentiality<Default<Line[], []>, readonly [Me]>>;
  saved: Default<string, "">;
}
const type = handler<{ detail: { value: string } }, State>(({ detail }, s) => { s.secret = detail.value; });
const team = handler<void, State>((_, s) => { s.pair = s.team; });
const plain = handler<void, State>((_, s) => { s.plain = s.secret; });
const wide = handler<void, State>((_, s) => { s.wide = s.secret; });
const pair = handler<void, State>((_, s) => { s.pair = s.secret; });
const both = handler<void, State>((_, s) => { s.pair = s.team + s.secret; });
const box = handler<void, State>((_, s) => { s.box = { words: s.secret, n: 1 }; });
const branch = handler<void, State>((_, s) => { if (s.secret !== "") s.wide = "written"; });
const line = handler<void, State>((_, s) => { s.lines.push({ text: s.secret }); });
const save = handler<void, State>((_, s) => { s.saved = s.lines.at(0)?.text ?? "no line"; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-input value={s.secret} oncf-input={type(s)} />
  <button onClick={team(s)}>Team</button>
  <button onClick={plain(s)}>Plain</button><button onClick={wide(s)}>Wide</button>
  <button onClick={pair(s)}>Pair</button><button onClick={both(s)}>Both</button>
  <button onClick={box(s)}>Box</button><button onClick={branch(s)}>Branch</button>
  <button onClick={line(s)}>Line</button><button onClick={save(s)}>Save</button>
  <p>{s.saved}</p><i>{s.plain}</i><i>{s.wide}</i><i>{s.pair}</i><i>{s.box?.words ?? "-"}</i>
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let secret = on("cf-input", "cf-input", json!({ "value": "secret" }));
    committed(&app.fire(0, secret).await);
    // The declaration of this field allows the same readers as the value.
    app.fire(0, click("Team")).await;
    let kept = ["-", "-", "team", "-"];
    assert_eq!(texts(app.view(0), "i"), kept);
    for name in ["Plain", "Wide", "Pair", "Both", "Box", "Branch"] {
        let press = app.fire(0, click(name)).await;
        assert!(
            !matches!(press.outcome, Some(Outcome::Committed { .. })),
            "{name}: {:?}",
            press.outcome
        );
        assert_eq!(texts(app.view(0), "i"), kept, "{name}");
    }
    app.fire(0, click("Line")).await;
    let save = app.fire(0, click("Save")).await;
    assert!(
        matches!(save.outcome, Some(Outcome::Refused { .. })),
        "{:?}",
        save.outcome
    );
    assert_eq!(texts(app.view(1), "p"), [""]);
    app.shutdown().await;
}
