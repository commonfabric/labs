//! DATA-15. A field that names a row which its reader does not have: the row was
//! removed, or it is of somebody else's own list.

use super::*;
use commonfabric_core_exec::space_instance::reserved_instance;
use commonfabric_core_ir::plan::{Scope, TypeDef, decode_executable};
use commonfabric_core_server::protocol::{FirstMessage, Positions};
use commonfabric_core_store::binding::Store;

const PAGE: &str = r#"
import {
  type Default, generateText, handler, pattern, type PatternState, type PerSession,
  type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
interface Note { text: string }
interface Pick { word: string; note: Note }
interface State { notes: LIST; count: Default<number, 0>; FIELD }
const write = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.notes.push({ text: detail.value });
});
const drop = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const choose = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) { CHOOSE }
});
const more = handler<void, State>((_, s) => { s.count = s.count + 1; });
const use = handler<void, State>((_, s) => { USE });
const edit = handler<{ note: Note }, State>(({ note }, s) => { note.text = "edited"; s.count = 100; });
LINE
export default pattern((s: PatternState<State>) => { const send = edit(s); return { [UI]: <main>
  <cf-input value="" oncf-input={write(s)} />
  <button onClick={drop(s)}>Drop</button><button onClick={choose(s)}>Choose</button>
  <button onClick={more(s)}>More</button><button onClick={use(s)}>Use</button>
  <em>{s.count}</em><nav>{s.notes.map((note) => <i>{note.text}</i>)}</nav>
  BODYANSWER
</main> }; });"#;

const LINE: &str = "const Line = pattern((s: PatternState<{ note: Note }>) => ({
  [UI]: <p><strong>{s.note.text}</strong>.</p>,
}));";

const SHARED: &str = "PerSpace<Default<Note[], []>>";
const OWN: &str = "PerUser<Default<Note[], []>>";

struct Page<'a> {
    list: &'a str,
    field: &'a str,
    choose: &'a str,
    using: &'a str,
    body: &'a str,
}

impl Page<'_> {
    /// The same page, served by the engine and by the directory.
    fn plans(&self) -> [CompiledPlan; 2] {
        self.sources().map(|source| compile(&source))
    }

    fn sources(&self) -> [String; 2] {
        let line = if self.body.contains("<Line") {
            LINE
        } else {
            ""
        };
        let page = PAGE
            .replace("LINE", line)
            .replace("LIST", self.list)
            .replace("FIELD", self.field)
            .replace("CHOOSE", self.choose)
            .replace("USE", self.using)
            .replace("BODY", self.body);
        let answer = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;
        ["", answer].map(|answer| page.replace("ANSWER", answer))
    }
}

/// The page, with rows and records that need not name a note.
fn optional(page: &Page) -> [CompiledPlan; 2] {
    let state = "\ninterface State";
    let [required, optional] =
        ["note", "note?"].map(|n| format!("word: string; {n}: Note }}{state}"));
    page.sources().map(|source| {
        assert!(source.contains(&required));
        compile(&source.replace(&required, &optional))
    })
}

fn gesture(step: &str) -> Gesture<'_> {
    if [
        "Drop", "Choose", "More", "Use", "Edit", "Write", "Share", "Add", "Need",
    ]
    .contains(&step)
    {
        click(step)
    } else {
        on("cf-input", "cf-input", json!({ "value": step }))
    }
}

async fn fire(app: &mut Harness, person: usize, step: &str) -> Delivery {
    let answer = app.fire(person, gesture(step)).await;
    assert!(
        matches!(answer.outcome, Some(Outcome::Committed { .. })),
        "{step}: {:?}",
        answer.outcome
    );
    answer
}

/// All that a new session of a person gets, but for the number of commits of the
/// space and the identifiers, which name the session.
async fn sent(app: &Harness, signer: u8) -> FirstMessage {
    let mut first = app.first(signer).await;
    first.positions = Positions::default();
    first.dictionaries.identifiers.fill(0);
    first
}

fn sees(app: &Harness, person: usize, tag: &str, texts_: &[&str], when: &str) {
    assert_eq!(
        texts(app.view(person), tag),
        texts_,
        "person {person}: {when}"
    );
}

/// The page compares the field, reads through it and hands it to a drawn pattern.
/// The space goes on, for both people and after a reload.
#[tokio::test]
async fn a_field_whose_row_was_removed_reads_as_absent() {
    const BODY: &str = r#"<b>{s.chosen === undefined ? "none" : "one"}</b><b>{s.chosen?.text ?? "nothing"}</b>
      {s.chosen !== undefined && <Line note={s.chosen} />}
      {s.notes.map((note) => <h3>{note === s.chosen ? "this" : "other"}</h3>)}"#;
    for (list, scope) in [
        (SHARED, "PerSpace"),
        (SHARED, "PerUser"),
        (OWN, "PerSpace"),
        (OWN, "PerUser"),
    ] {
        let page = Page {
            list,
            field: &format!("chosen?: {scope}<Note>"),
            choose: "s.chosen = first;",
            using: r#"s.count = s.count + (s.chosen?.text === undefined ? 10 : 20);"#,
            body: BODY,
        };
        for plan in page.plans() {
            let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
            fire(&mut app, 0, "one").await;
            fire(&mut app, 0, "two").await;
            let unset = sent(&app, 2).await;
            fire(&mut app, 0, "Choose").await;
            let when = format!("{list} {scope}");
            sees(&app, 0, "b", &["one", "one"], &when);
            sees(&app, 0, "strong", &["one"], &when);
            sees(&app, 0, "h3", &["this", "other"], &when);
            let second = if (list, scope) == (SHARED, "PerSpace") {
                ["one", "one"]
            } else {
                ["none", "nothing"]
            };
            sees(&app, 1, "b", &second, &when);
            // Nobody else learns that a person chose for themselves.
            if scope == "PerUser" {
                assert_eq!(sent(&app, 2).await, unset, "{when}");
            }
            // Another field of the same row is written by somebody who may not have
            // the row that this one names.
            fire(&mut app, 1, "More").await;
            sees(&app, 0, "b", &["one", "one"], &when);
            let chosen = sent(&app, 2).await;

            fire(&mut app, 0, "Drop").await;
            for person in [0, 1] {
                sees(&app, person, "b", &["none", "nothing"], &when);
                sees(&app, person, "strong", &[], &when);
            }
            sees(&app, 0, "h3", &["other"], &when);
            // A row of the first person's own list is the same to the second one
            // before and after.
            if list == OWN {
                assert_eq!(sent(&app, 2).await, chosen, "{when}");
            }
            // A handler finds the field absent as well.
            fire(&mut app, 1, "Use").await;
            fire(&mut app, 0, "Use").await;
            for person in [0, 1] {
                sees(&app, person, "em", &["21"], &when);
                app.reload(person).await;
                sees(&app, person, "b", &["none", "nothing"], &when);
                sees(&app, person, "em", &["21"], &when);
            }
            fire(&mut app, 0, "Choose").await;
            sees(&app, 0, "b", &["one", "two"], &when);
            sees(&app, 0, "h3", &["this"], &when);
            app.shutdown().await;
        }
    }
}

/// An optional member is absent and a list leaves the row out. A required member
/// has no form for that, so the page loses what it reads through it, and nothing
/// else.
#[tokio::test]
async fn a_required_reference_loses_only_what_is_read_through_it() {
    let page = Page {
        list: SHARED,
        field: "pair?: PerSpace<{ word: string; note: Note }>; maybe?: PerSpace<{ word: string; note?: Note }>; \
                group?: PerSpace<{ word: string; notes: Note[] }>; picks: PerSpace<Default<Pick[], []>>",
        choose: r#"s.pair = { word: "pair", note: first }; s.maybe = { word: "maybe", note: first };
            s.group = { word: "group", notes: s.notes.slice(0, 2) }; s.picks.push({ word: "pick", note: first });"#,
        using: r#"s.count = s.pair?.word === "pair" && s.group?.notes.length === 1 ? 10 : 20;"#,
        body: r#"{s.pair !== undefined && <div><h3>{s.pair.word}</h3><b>{s.pair.note.text}</b></div>}
          {s.maybe !== undefined && <div><h3>{s.maybe.word}</h3><b>{s.maybe.note?.text ?? "nothing"}</b></div>}
          {s.group !== undefined && <div><h3>{s.group.word}</h3><b>{s.group.notes.length}</b></div>}
          {s.picks.map((pick) => <div><h3>{pick.word}</h3><b>{pick.note.text}</b><Line note={pick.note} /></div>)}
          {s.picks.map((pick) => s.notes.some((note) => note === pick.note) ? <h4>here</h4> : <h4>away</h4>)}"#,
    };
    let words = ["pair", "maybe", "group", "pick"];
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        for person in [0, 1] {
            sees(&app, person, "h3", &words, served);
            sees(&app, person, "b", &["one", "one", "2", "one"], served);
            sees(&app, person, "strong", &["one"], served);
            sees(&app, person, "h4", &["here"], served);
        }
        fire(&mut app, 1, "Drop").await;
        fire(&mut app, 1, "Use").await;
        for reload in [false, true] {
            for person in [0, 1] {
                if reload {
                    app.reload(person).await;
                }
                sees(&app, person, "h3", &words, served);
                sees(&app, person, "b", &["", "nothing", "1", ""], served);
                sees(&app, person, "strong", &[""], served);
                sees(&app, person, "h4", &["away"], served);
                sees(&app, person, "em", &["10"], served);
            }
        }
        app.shutdown().await;
    }
}

/// The second person's page still has the row when they press. The press writes no
/// row, and the next one works.
#[tokio::test]
async fn a_press_on_a_removed_row_is_refused_alone() {
    let page = Page {
        list: SHARED,
        field: "picks: PerSpace<Default<Pick[], []>>",
        choose: r#"s.picks.push({ word: "pick", note: first });"#,
        using: "for (const pick of s.picks) pick.note.text = \"used\";",
        body: "{s.picks.map((pick) => <button onClick={() => send({ note: pick.note })}>Edit</button>)}",
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        let early = app.submit(1, gesture("Edit"));
        fire(&mut app, 0, "Drop").await;
        let early = app.settle(early).await;
        // The handler of the last one reads the row through the stored field.
        for outcome in [
            early.outcome,
            app.fire(1, gesture("Edit")).await.outcome,
            app.fire(0, gesture("Use")).await.outcome,
        ] {
            assert!(
                matches!(&outcome, Some(Outcome::Refused { reason }) if reason.class() == ReasonClass::NotFound),
                "{served}: {outcome:?}"
            );
        }
        fire(&mut app, 1, "More").await;
        for person in [0, 1] {
            sees(&app, person, "i", &["two"], served);
            sees(&app, person, "em", &["1"], served);
        }
        app.shutdown().await;
    }
}

/// A tab keeps its choice to itself, so nothing tells the server that the choice
/// names a row which somebody else has removed.
#[tokio::test]
async fn a_choice_of_a_tab_whose_row_was_removed_is_absent() {
    let page = Page {
        list: SHARED,
        field: "chosen?: PerSession<Note>; pair?: PerSession<{ word: string; note: Note }>",
        choose: r#"s.chosen = first; s.pair = { word: "pair", note: first };"#,
        using: r#"s.count = s.count + (s.chosen === undefined ? 10 : 20) + (s.pair?.word === "pair" ? 1 : 2); s.chosen = undefined;"#,
        body: r#"<b>{s.chosen === undefined ? "none" : s.chosen.text}</b>
          {s.pair !== undefined && <div><h3>{s.pair.word}</h3><b>{s.pair.note.text}</b></div>}"#,
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        sees(&app, 0, "b", &["one", "one"], served);
        fire(&mut app, 1, "Drop").await;
        sees(&app, 0, "b", &["none", ""], served);
        sees(&app, 0, "h3", &["pair"], served);
        fire(&mut app, 0, "Use").await;
        for person in [0, 1] {
            sees(&app, person, "em", &["11"], served);
        }
        fire(&mut app, 0, "Choose").await;
        sees(&app, 0, "b", &["two", "two"], served);
        app.shutdown().await;
    }
}

/// No list is on the page, and no view reads through the choice.
#[tokio::test]
async fn a_page_that_only_compares_a_choice_learns_of_the_removal() {
    let page = Page {
        list: SHARED,
        field: "chosen?: PerSession<Note>; several?: PerSession<{ notes: Note[] }>; pinned?: PerSpace<Note>",
        choose: "s.chosen = first; s.several = { notes: s.notes.slice(0, 2) };",
        using: "s.count = s.count + (s.chosen === undefined ? 10 : 20); s.pinned = s.notes.at(0);",
        body: r#"<b>{s.chosen === undefined ? "none" : "one"}</b><h3>{s.several?.notes.length}</h3>
          <strong>{s.pinned === undefined ? "no pin" : s.pinned === s.chosen ? "both" : "pinned"}</strong>"#,
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        sees(&app, 0, "b", &["one"], served);
        sees(&app, 0, "h3", &["2"], served);
        fire(&mut app, 1, "Drop").await;
        sees(&app, 0, "b", &["none"], served);
        sees(&app, 0, "h3", &["1"], served);
        fire(&mut app, 0, "Use").await;
        sees(&app, 0, "em", &["10"], served);
        fire(&mut app, 0, "Choose").await;
        sees(&app, 0, "b", &["one"], served);
        sees(&app, 0, "strong", &["both"], served);
        // The other person has chosen nothing.
        sees(&app, 1, "strong", &["pinned"], served);
        fire(&mut app, 0, "Drop").await;
        for person in [0, 1] {
            sees(&app, person, "strong", &["no pin"], served);
        }
        app.shutdown().await;
    }
}

/// The page shows another list, which the browser draws by itself, and only compares
/// the choice. No text of the chosen row is on the page.
#[tokio::test]
async fn a_choice_from_a_list_that_the_page_does_not_show_is_absent_after_the_removal() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Note { text: string }
interface Line { word: string }
interface State { notes: Default<Note[], []>; lines: Default<Line[], []>; chosen?: PerSession<Note> }
const write = handler<void, State>((_, s) => { s.notes.push({ text: "note" }); });
const drop = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const add = handler<void, State>((_, s) => { s.lines.push({ word: "line" }); });
const choose = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.chosen = first;
});
const need = handler<void, State>((_, s) => {
  if (s.chosen !== undefined) throw new Error("chosen");
  s.lines.push({ word: "free" });
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={write(s)}>Write</button><button onClick={drop(s)}>Drop</button>
  <button onClick={add(s)}>Add</button><button onClick={choose(s)}>Choose</button>
  <button onClick={need(s)}>Need</button>
  <b>SHOWN</b>COUNT{s.lines.map((line) => <i>{line.word}</i>)}
</main> }));"#;
    // The browser draws the page if a press can change the number.
    let pages = ["", "<em>{s.lines.length}</em>"]
        .into_iter()
        .flat_map(|count| {
            [
                (r#"{s.chosen === undefined ? "none" : "one"}"#, "one", count),
                (r#"{s.chosen?.text ?? "none"}"#, "note", count),
            ]
        });
    for (shown, chosen, count) in pages {
        let when = format!("{shown} {count}");
        let page = source.replace("SHOWN", shown).replace("COUNT", count);
        let mut app = Harness::everyone_writes(compile(&page), &[1, 2]).await;
        for step in ["Write", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        let added = app.submit(0, click("Add"));
        assert_eq!(texts(&added.predicted, "i"), ["line"], "{when}");
        assert_eq!(texts(&added.predicted, "b"), [chosen], "{when}");
        if !count.is_empty() {
            assert_eq!(texts(&added.predicted, "em"), ["1"], "{when}");
        }
        app.settle(added).await;
        app.fire(0, click("Need")).await;
        assert!(app.view(0).refused, "{when}");
        sees(&app, 0, "i", &["line"], &when);

        fire(&mut app, 1, "Drop").await;
        sees(&app, 0, "b", &["none"], &when);
        fire(&mut app, 0, "Need").await;
        sees(&app, 0, "i", &["line", "free"], &when);
        fire(&mut app, 1, "Write").await;
        fire(&mut app, 0, "Choose").await;
        sees(&app, 0, "b", &[chosen], &when);
        app.shutdown().await;
    }
}

/// A handler removes a row and then what names it. Each way to look for that gives
/// the same rows. The next event finds the reference absent.
#[tokio::test]
async fn a_handler_finds_what_names_the_row_that_it_removed() {
    for find in [
        "for (const p of s.picks) { if (p.note === one) s.picks.remove(p); }",
        "for (const p of s.picks.filter((p) => p.note === one)) s.picks.remove(p);",
        r#"for (const p of s.picks.filter((p) => p.note === one && p.word !== "z")) s.picks.remove(p);"#,
        r#"for (const p of s.picks.filter((p) => p.word !== "z" && one === p.note)) s.picks.remove(p);"#,
        "const p = s.picks.find((p) => p.note === one); if (p !== undefined) s.picks.remove(p);",
        "const p = s.picks.at(0); if (p !== undefined && s.picks.some((p) => p.note === one)) s.picks.remove(p);",
    ] {
        let page = Page {
            list: SHARED,
            field: "chosen?: PerSpace<Note>; picks: PerSpace<Default<Pick[], []>>",
            choose: r#"s.chosen = first; s.picks.push({ word: "named", note: first }); s.picks.push({ word: "bare" });"#,
            using: &format!(
                "const one = s.notes.at(0); if (one !== undefined && s.count === 0) {{
                  s.notes.remove(one); {find} s.count = s.chosen === one ? 1 : 2;
                }} else s.count = s.chosen === undefined ? 10 : 20;"
            ),
            body: "{s.picks.map((p) => <b>{p.word}</b>)}",
        };
        for (plan, served) in optional(&page).into_iter().zip(["engine", "directory"]) {
            let when = format!("{served}: {find}");
            let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
            for step in ["one", "two", "Choose", "Use"] {
                fire(&mut app, 0, step).await;
            }
            for person in [0, 1] {
                sees(&app, person, "b", &["bare"], &when);
                sees(&app, person, "em", &["1"], &when);
            }
            fire(&mut app, 1, "Use").await;
            sees(&app, 0, "em", &["10"], &when);
            app.shutdown().await;
        }
    }
}

/// A page that holds a whole list can count its rows before the answer. A handler
/// that also looks at a reference to a removed note, or to a note of another person,
/// gets the count of the server there or waits for it.
#[tokio::test]
async fn a_page_counts_rows_beside_an_absent_note_like_the_server() {
    let chosen = ("chosen?: PerSession<Note>", "chosen");
    let pinned = ("pinned?: PerSpace<Note>", "pinned");
    for (list, (field, name), dropped, counts) in [
        (SHARED, chosen, false, ["11", "1"]),
        (SHARED, chosen, true, ["1", "1"]),
        (SHARED, pinned, false, ["11", "11"]),
        (SHARED, pinned, true, ["1", "1"]),
        (OWN, pinned, false, ["11", "1"]),
        (OWN, pinned, true, ["1", "1"]),
    ] {
        let page = Page {
            list,
            field: &format!("words: PerSpace<Default<Word[], []>>; {field}"),
            choose: &format!(r#"s.words.push({{ word: "a" }}); s.{name} = first;"#),
            using: &format!("s.count = s.words.length + (s.{name} === undefined ? 0 : 10);"),
            body: "{s.words.map((w) => <b>{w.word}</b>)}",
        };
        for (source, served) in page.sources().into_iter().zip(["engine", "directory"]) {
            let plan = compile(&source.replace(
                "\ninterface State",
                "\ninterface Word { word: string }\ninterface State",
            ));
            let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
            for step in ["one", "Choose", "More", "More"] {
                fire(&mut app, 0, step).await;
            }
            if dropped {
                fire(&mut app, 0, "Drop").await;
            }
            for (person, count) in counts.into_iter().enumerate() {
                let when = format!("{served}, {list}, {name}, removed: {dropped}, {person}");
                fire(&mut app, person, "More").await;
                let before = texts(app.view(person), "em");
                let used = app.submit(person, gesture("Use"));
                let early = texts(&used.predicted, "em");
                let waits = served == "directory" || name == "pinned" || dropped && person == 0;
                assert_eq!(early == [count], !waits, "{when}: {early:?}");
                assert!(early == [count] || early == before, "{when}: {early:?}");
                app.settle(used).await;
                sees(&app, person, "em", &[count], &when);
            }
            app.shutdown().await;
        }
    }
}

/// A handler that changes other parts of a list whose rows name a removed row
/// keeps what the rows name. The undo shows it again.
#[tokio::test]
async fn a_row_keeps_what_it_names_when_its_list_changes() {
    for (using, words, notes) in [
        (
            r#"const p = s.picks.at(0); if (p !== undefined) p.word = "written";"#,
            &["written", "b"][..],
            &["one", "one"][..],
        ),
        (
            r#"s.picks.push({ word: "third" });"#,
            &["a", "b", "third"],
            &["one", "one", "nothing"],
        ),
        (
            "const p = s.picks.at(1); if (p !== undefined) s.picks.remove(p);",
            &["a"],
            &["one"],
        ),
    ] {
        let page = Page {
            list: SHARED,
            field: "picks: PerSpace<Default<Pick[], []>>",
            choose: r#"s.picks.push({ word: "a", note: first }); s.picks.push({ word: "b", note: first });"#,
            using,
            body: r#"{s.picks.map((p) => <div><h3>{p.word}</h3><b>{p.note?.text ?? "nothing"}</b></div>)}"#,
        };
        for (plan, served) in optional(&page).into_iter().zip(["engine", "directory"]) {
            let when = format!("{served}: {using}");
            let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
            for step in ["one", "two", "Choose"] {
                fire(&mut app, 0, step).await;
            }
            let drop = fire(&mut app, 0, "Drop").await;
            sees(&app, 1, "b", &["nothing", "nothing"], &when);
            fire(&mut app, 1, "Use").await;
            let (space, mut app) = again(app, plan).await;
            let event = drop.submission.event.unwrap().client_event_id;
            undo(&app, &space, &event).await;
            for person in [0, 1] {
                app.reload(person).await;
                sees(&app, person, "h3", words, &when);
                sees(&app, person, "b", notes, &when);
            }
            app.shutdown().await;
        }
    }
}

/// The space of a page can have been in this state for a long time. The undo of the
/// removal brings the row back, and the field names it again. The undo ends the
/// connections of the space, so each page opens again.
#[tokio::test]
async fn a_field_shows_its_row_again_after_an_undo() {
    let page = Page {
        list: SHARED,
        field: "chosen?: PerSpace<Note>; pair?: PerSpace<{ word: string; note: Note }>",
        choose: r#"s.chosen = first; s.pair = { word: "pair", note: first };"#,
        using: "",
        body: r#"<b>{s.chosen === undefined ? "none" : s.chosen.text}</b>
          {s.pair !== undefined && <div><h3>{s.pair.word}</h3><b>{s.pair.note.text}</b></div>}"#,
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        let drop = fire(&mut app, 0, "Drop").await;
        let (space, mut app) = again(app, plan).await;
        for person in [0, 1] {
            sees(&app, person, "b", &["none", ""], served);
            sees(&app, person, "h3", &["pair"], served);
        }
        fire(&mut app, 1, "More").await;
        undo(
            &app,
            &space,
            &drop.submission.event.unwrap().client_event_id,
        )
        .await;
        for person in [0, 1] {
            app.reload(person).await;
            sees(&app, person, "b", &["one", "one"], served);
            sees(&app, person, "em", &["1"], served);
        }
        app.shutdown().await;
    }
}

/// A person types at the start of the text of an instance, which has had `base`
/// edits.
async fn types(app: &Harness, plan: &CompiledPlan, instance: [u8; 32], base: u64, typed: &str) {
    use commonfabric_core_abi::collaborative::{EDIT, Editor, Occurrence, Submission};
    let shown = commonfabric_core_ir::plan::decode_executable(&plan.plan_bytes).unwrap();
    assert_eq!(
        commonfabric_core_ir::plan::executable_hash(&shown)
            .unwrap()
            .0,
        plan.plan_hash
    );
    let hash = plan.plan_hash;
    let (template, hole, _) = shown.shared_editors().next().unwrap();
    let edit = Submission {
        editor: Editor {
            sub_id: 1,
            view: shown.templates[&template].view.0,
            hole: hole.0,
            at: Some(Occurrence {
                space: installed::id(7),
                instance,
                path: vec![],
                plan: hash,
                template: template.0,
                row: None,
                mount: 1,
            }),
        },
        base,
        changes: vec![commonfabric_core_ir::collaborative::Change {
            from: 0,
            to: 0,
            insert: typed.encode_utf16().collect(),
        }],
    };
    owner_sends(app, &instance, EDIT, Some(hash), edit.encode().unwrap()).await;
}

/// The text and the field are in one row. A person types while the field names a
/// removed row, and the field names it again after the undo.
#[tokio::test]
async fn typing_keeps_the_field_beside_the_text() {
    let page = Page {
        list: SHARED,
        field: "text: Default<Text, \"\">; chosen?: PerSpace<Note>",
        choose: "s.chosen = first;",
        using: "",
        body: r#"<cf-code-editor $value={s.text} /><h3>{s.text.length}</h3>
          <b>{s.chosen === undefined ? "none" : s.chosen.text}</b>"#,
    };
    for (source, served) in page.sources().into_iter().zip(["engine", "directory"]) {
        let plan = compile(&source.replacen("import {", "import { type Text,", 1));
        let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        let drop = fire(&mut app, 0, "Drop").await.submission.event.unwrap();
        let (space, mut app) = again(app, plan.clone()).await;
        let instance = drop.instance.as_slice().try_into().unwrap();
        types(&app, &plan, instance, 0, "typed").await;
        for (undone, chosen) in [(false, "none"), (true, "one")] {
            if undone {
                undo(&app, &space, &drop.client_event_id).await;
            }
            for person in [0, 1] {
                app.reload(person).await;
                sees(&app, person, "h3", &["5"], served);
                sees(&app, person, "b", &[chosen], served);
            }
        }
        app.shutdown().await;
    }
}

/// The text and a position in it are in one row. The position moves with each edit
/// before it, by a handler or by a person who types. A later handler reads it there.
#[tokio::test]
async fn a_position_beside_its_text_moves_with_each_edit() {
    let page = Page {
        list: SHARED,
        field: "text: Default<Text, \"abcdef\">; mark?: TextRange; read: Default<number, 0>",
        choose: "s.mark = s.text.range(2, 4);",
        using: r#"s.read = s.mark?.from ?? 0; s.text.applyChanges([{ from: 0, to: 0, insert: "!!" }]);"#,
        body: r#"<cf-code-editor $value={s.text} /><h3>{s.read}</h3>
          <b>{s.mark === undefined ? "none" : s.text.slice(s.mark.from, s.mark.to)}</b>"#,
    };
    for (source, served) in page.sources().into_iter().zip(["engine", "directory"]) {
        let plan = compile(&source.replacen("import {", "import { type Text, type TextRange,", 1));
        let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
        for step in ["one", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        let used = fire(&mut app, 0, "Use").await.submission.event.unwrap();
        let instance = used.instance.as_slice().try_into().unwrap();
        for person in [0, 1] {
            app.reload(person).await;
            sees(&app, person, "b", &["cd"], served);
            sees(&app, person, "h3", &["2"], served);
        }
        types(&app, &plan, instance, 1, "typed").await;
        app.reload(0).await;
        sees(&app, 0, "b", &["cd"], served);
        fire(&mut app, 0, "Use").await;
        let (_, app) = again(app, plan).await;
        for person in [0, 1] {
            sees(&app, person, "b", &["cd"], served);
            sees(&app, person, "h3", &["9"], served);
        }
        app.shutdown().await;
    }
}

/// A handler that writes a whole record back writes what it read. The other field
/// of the same row, which it did not write, still names its row after the undo.
#[tokio::test]
async fn a_record_that_a_handler_writes_back_has_what_it_read() {
    let page = Page {
        list: SHARED,
        field: "chosen?: PerSpace<Note>; maybe?: PerSpace<{ word: string; note?: Note }>",
        choose: r#"s.chosen = first; s.maybe = { word: "maybe", note: first };"#,
        using: r#"if (s.maybe !== undefined) s.maybe = { ...s.maybe, word: "written" };"#,
        body: r#"<b>{s.chosen?.text ?? "none"}</b>
          {s.maybe !== undefined && <div><h3>{s.maybe.word}</h3><b>{s.maybe.note?.text ?? "nothing"}</b></div>}"#,
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
        for step in ["one", "two", "Choose", "Use"] {
            fire(&mut app, 0, step).await;
        }
        sees(&app, 0, "b", &["one", "one"], served);
        let drop = fire(&mut app, 0, "Drop").await;
        fire(&mut app, 0, "Use").await;
        let (space, mut app) = again(app, plan).await;
        undo(
            &app,
            &space,
            &drop.submission.event.unwrap().client_event_id,
        )
        .await;
        app.reload(0).await;
        sees(&app, 0, "h3", &["written"], served);
        sees(&app, 0, "b", &["one", "nothing"], served);
        app.shutdown().await;
    }
}

const MOUNTED: &str = r#"
import { handler, pattern, UI, type PatternState, type Default, type Members, type PerSpace, type PerUser,
  type InstanceRef, type Verb } from "@commonfabric/pattern-language";
interface Row { text: string }
interface Board { notes: PerSpace<Default<Row[], []>>; chosen?: SCOPE<Row>; count: Default<number, 0> }
const add = handler<void, Board>((_, s) => { s.notes.push({ text: "one" }); });
const drop = handler<void, Board>((_, s) => { const first = s.notes.at(0); if (first !== undefined) s.notes.remove(first); });
const choose = handler<void, Board>((_, s) => { s.chosen = s.notes.at(0); });
const more = handler<void, Board>((_, s) => { s.count = s.count + 1; });
export const Note = pattern((s: PatternState<Board>) => ({
  title: "Note", toggle: more(s),
  [UI]: <section><button onClick={add(s)}>Add</button><button onClick={drop(s)}>Drop</button>
    <button onClick={choose(s)}>Choose</button><button onClick={more(s)}>More</button>
    <b>{s.chosen === undefined ? "nothing" : s.chosen.text}</b></section>,
}));
interface Pin { pinned: Default<boolean, false> }
const toggle = handler<void, Pin>((_, s) => { s.pinned = !s.pinned; });
export const Poll = pattern((s: PatternState<Pin>) => ({ title: "Poll", toggle: toggle(s), [UI]: <strong>Poll</strong> }));
interface Card { title: string; toggle: Verb<void> }
interface Reader { items: Members<Card>; cards: Default<{name: string}[], []> }
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({ [UI]: <div>{s.item}</div> }));
export const Gallery = pattern((s: PatternState<Pin>) => {
  const note = Note({});
  const poll = Poll({});
  return { [UI]: <div><Adapter item={note}/><Adapter item={poll}/></div> };
});
export default pattern((s: PatternState<Reader>) => ({ [UI]: <main>{s.cards.map(card => <p>{card.name}</p>)}
    <nav>{s.items.map(item => <div>{item}<h3>{item.title}</h3></div>)}</nav>
  </main> }));"#;

/// The page shows another instance, and the field and the row belong to that one.
#[tokio::test]
async fn an_instance_on_a_page_can_be_used_after_a_row_was_removed() {
    let run = async {
        for scope in ["PerSpace", "PerUser"] {
            let page = compile(&MOUNTED.replace("SCOPE", scope));
            let mut app = Harness::members(page, &[1, 2], None).await;
            for step in ["Add", "Add", "Choose", "Drop", "More", "Add", "Choose"] {
                let answer = app.fire(0, click(step).nth(0)).await;
                assert!(
                    matches!(answer.outcome, Some(Outcome::Committed { .. })),
                    "{scope} {step}: {:?}",
                    answer.outcome
                );
            }
            app.shutdown().await;
        }
    };
    tokio::task::LocalSet::new().run_until(run).await;
}

/// Starts the server again, and returns the instance that has the space's verbs.
async fn again(app: Harness, plan: CompiledPlan) -> ([u8; 32], Harness) {
    let dir = app.stop().await;
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let space = *reserved_instance(&store).unwrap().as_bytes();
    store.park().unwrap();
    (space, Harness::start(dir, plan, &[1, 2]).await)
}

/// Undoes an event as the owner of the space.
async fn undo(app: &Harness, instance: &[u8; 32], event: &[u8]) {
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    let argument = commonfabric_core_server::protocol::call::Value::Bytes(event.to_vec());
    let arguments = commonfabric_core_abi::space::arguments(&[(1, argument)].into()).unwrap();
    owner_sends(app, instance, SpaceVerbId::Undo as u32, None, arguments).await;
}

/// Sends an event as the owner of the space, from a page if it names a plan.
async fn owner_sends(
    app: &Harness,
    instance: &[u8; 32],
    handler: u32,
    plan: Option<[u8; 32]>,
    arguments: Vec<u8>,
) {
    use commonfabric_core_abi::session::ClientKind;
    use commonfabric_core_server::protocol::{ClientMessage, EventMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let url = format!("ws://{}/ws", app.addr);
    let kind = plan.map_or(ClientKind::Row, |_| socket::browser());
    let (mut owner, _) = socket::open_kind(url, 1, kind).await;
    let event = ClientMessage::Event(EventMessage {
        instance: instance.to_vec(),
        space: installed::id(7).to_vec(),
        handler,
        client_event_id: vec![handler as u8; 32],
        plan,
        created_at_ms: std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as f64,
        arguments,
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    });
    owner
        .send(Message::Binary(event.encode().unwrap().into()))
        .await
        .unwrap();
    let outcome = socket::outcome(&mut owner, &[handler as u8; 32]).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
}

/// What a tab says is not proof of a row. A handler can use the rest of a value
/// whose note was removed, but it stores no name of a row that the person who
/// presses does not have.
#[tokio::test]
async fn a_handler_stores_no_missing_row_that_only_a_tab_names() {
    let form = [
        (
            "s.pair = { word: \"pair\", note: first };",
            "s.pair",
            "note: Note",
        ),
        ("s.count = 0;", "s.lines.at(0)", "note: Note"),
        ("s.count = 0;", "s.lines.at(0)", "note?: Note"),
    ];
    for (choose, held, note) in form {
        for (using, required) in [
            ("s.count = held.word.length;", Some("4")),
            (
                "s.pair = { word: \"again\", note: held.note }; s.count = 5;",
                Some("5"),
            ),
            ("s.kept = held.note; s.count = 6;", None),
            (
                "s.packed = { word: \"packed\", note: held.note }; s.count = 6;",
                None,
            ),
            (
                "s.several.push({ word: \"pushed\", note: held.note }); s.count = 6;",
                None,
            ),
        ] {
            let page = Page {
                list: SHARED,
                field: "pair?: PerSession<Pick>; lines: PerSession<Default<Pick[], []>>; \
                    kept?: PerSpace<Note>; packed?: PerSpace<Pick>; several: PerSpace<Default<Pick[], []>>",
                choose,
                using: &format!("const held = {held}; if (held !== undefined) {{ {using} }}"),
                body: r#"<b>{s.kept === undefined ? "none" : "one"}</b><b>{s.packed?.word ?? "none"}</b><b>{s.several.length}</b>
                  {s.notes.slice(0, 1).map((note) => <button onClick={() => send({ note })}>Edit</button>)}"#,
            };
            let line = |source: String| {
                let push = "s.lines.push({ word: \"line\", note });";
                let source = source.replace("note.text = \"edited\"; s.count = 100;", push);
                compile(&source.replace(
                    "word: string; note: Note }\ninterface State",
                    &format!("word: string; {note} }}\ninterface State"),
                ))
            };
            for (source, served) in page.sources().into_iter().zip(["engine", "directory"]) {
                let when = format!("{served}: {held}, {note}, {using}");
                let mut app = Harness::everyone_writes(line(source), &[1, 2]).await;
                for step in ["one", "two", "Choose"] {
                    fire(&mut app, 0, step).await;
                }
                assert!(app.fire(0, gesture("Edit")).await.outcome.is_none());
                fire(&mut app, 1, "Drop").await;
                let count = required.or((note == "note?: Note").then_some("6"));
                let answer = app.fire(0, gesture("Use")).await.outcome;
                let refused = matches!(&answer, Some(Outcome::Refused { reason }) if *reason == Reason::new(ReasonClass::NotFound));
                assert_eq!(refused, count.is_none(), "{when}: {answer:?}");
                sees(&app, 1, "em", &[count.unwrap_or("0")], &when);
                if refused {
                    sees(&app, 1, "b", &["none", "none", "0"], &when);
                }
                fire(&mut app, 1, "More").await;
                app.shutdown().await;
            }
        }
    }
}

/// A stored field and a tab name the same removed row. The stored field may keep
/// it, so the tab decides nothing.
#[tokio::test]
async fn a_handler_writes_back_a_record_whose_row_a_tab_also_names() {
    let page = Page {
        list: SHARED,
        field: "pair?: PerSession<{ word: string; note: Note }>; packed?: PerSpace<{ word: string; note: Note }>",
        choose: r#"s.pair = { word: "pair", note: first }; s.packed = { word: "packed", note: first };"#,
        using: r#"if (s.pair?.word === "pair" && s.packed !== undefined) {
          s.packed = { ...s.packed, word: "again" }; s.count = 5;
        }"#,
        body: "<b>{s.packed?.word}</b>",
    };
    for (plan, served) in page.plans().into_iter().zip(["engine", "directory"]) {
        let mut app = Harness::everyone_writes(plan, &[1, 2]).await;
        for step in ["one", "two", "Choose"] {
            fire(&mut app, 0, step).await;
        }
        fire(&mut app, 1, "Drop").await;
        fire(&mut app, 0, "Use").await;
        for person in [0, 1] {
            sees(&app, person, "b", &["again"], served);
            sees(&app, person, "em", &["5"], served);
        }
        app.shutdown().await;
    }
}

/// A list that a person may not read names the same removed row as their tab.
/// They get the same answer as without it.
#[tokio::test]
async fn a_tab_does_not_learn_what_a_private_list_names() {
    let owner = format!(
        r#"readonly [{{ type: "https://commonfabric.org/cfc/atom/User"; subject: "{}" }}]"#,
        socket::key(1).did()
    );
    let page = Page {
        list: SHARED,
        field: &format!(
            "pair?: PerSession<{{ word: string; note: Note }}>; packed?: PerSpace<{{ word: string; note: Note }}>;
             picks: AllowListingSkip<Confidential<Default<Pick[], []>, {owner}>>"
        ),
        choose: r#"s.pair = { word: "pair", note: first };"#,
        using: r#"if (s.pair !== undefined) { s.packed = { word: "packed", note: s.pair.note }; s.count = 5; }"#,
        body: r#"<b>{s.packed?.word ?? "none"}</b>"#,
    };
    for (source, served) in page.sources().into_iter().zip(["engine", "directory"]) {
        let source = source
            .replacen("import {", "import { type AllowListingSkip, type Confidential,", 1)
            .replace(
                "note.text = \"edited\"; s.count = 100;",
                r#"s.picks.push({ word: "private", note });"#,
            )
            .replace(
                "<button onClick={use(s)}>",
                "{s.notes.slice(0, 1).map((note) => <button onClick={() => send({ note })}>Edit</button>)}<button onClick={use(s)}>",
            );
        for private in [false, true] {
            let when = format!("{served}: {private}");
            let mut app = Harness::everyone_writes(compile(&source), &[1, 2]).await;
            for step in ["one", "two"] {
                fire(&mut app, 0, step).await;
            }
            if private {
                fire(&mut app, 0, "Edit").await;
            }
            fire(&mut app, 1, "Choose").await;
            fire(&mut app, 0, "Drop").await;
            let answer = app.fire(1, gesture("Use")).await.outcome;
            assert!(
                matches!(&answer, Some(Outcome::Refused { reason }) if *reason == Reason::new(ReasonClass::NotFound)),
                "{when}: {answer:?}"
            );
            sees(&app, 0, "b", &["none"], &when);
            app.shutdown().await;
        }
    }
}

/// Each person can read only the notes that they wrote.
const OWN_NOTES: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, generateText,
  handler, listWithSkip, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface Note { text: string }
interface Pick { word: string; note: Note }
interface Half {
  word: string;
  note: Confidential<Note, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER;
  }]>;
}
interface State {
  halves: Default<Half[], []>;
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;
  picks: AllowListingSkip<Confidential<Default<Pick[], []>, Own>>;
  pair?: PerSession<Confidential<Pick, Own>>;
  lines: PerSession<Confidential<Default<Pick[], []>, Own>>;
}
const write = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
const name = handler<{ note: Note; word: Confidential<string, Own> }, State>(({ note, word }, s) => {
  s.picks.push({ word, note });
});
const share = handler<{ note: Note }, State>(({ note }, s) => { s.picks.push({ word: "shared", note }); });
const half = handler<{ note: Note }, State>(({ note }, s) => {
  s.halves.push({ word: "half", note });
});
const drop = handler<{ note: Note }, State>(({ note }, s) => { s.notes.remove(note); });
const choose = handler<{ note: Note }, State>(({ note }, s) => { CHOOSE });
const use = handler<void, State>((_, s) => { USE });
export default pattern((s: PatternState<State>) => {
  const named = name(s); const shared = share(s); const halved = half(s); const dropped = drop(s); const chosen = choose(s);
  const send = write(s);
  return { [UI]: <main>
    <button onClick={() => send({ text: "milk" })}>Write</button>
    <button onClick={use(s)}>Use</button>
    {listWithSkip(s.notes).map((note) => <p>
      <button onClick={() => named({ note, word: "named" })}>Name</button>
      <button onClick={() => shared({ note })}>Share</button>
      <button onClick={() => halved({ note })}>Half</button>
      <button onClick={() => dropped({ note })}>Drop</button>
      <button onClick={() => chosen({ note })}>Choose</button>
    </p>)}
    {listWithSkip(s.picks).map((pick) => <em>{pick.word}</em>)}
    {s.halves.map((half) => <em>{half.word}</em>)}
    ANSWER
  </main> };
});"#;

/// The note that a message names: a tag, the list, and the identifier.
fn named_note(message: &Submission) -> Vec<u8> {
    let arguments = &message.event.as_ref().unwrap().arguments;
    arguments[arguments.len() - 37..].to_vec()
}

/// What a tab states for its only list if that has one line: the note, and the word
/// if the handler reads it.
fn line(plan: &CompiledPlan, note: &[u8], word: bool) -> Vec<u8> {
    let plan = decode_executable(&plan.plan_bytes).unwrap();
    let mut lists = (plan.relations.iter())
        .filter(|(_, list)| list.scope == Scope::PerSession && list.fields.len() == 2);
    let (relation, list) = lists.next().unwrap();
    let mut bytes = vec![];
    for number in [0, 1, relation.0, 1] {
        bytes.extend(u32::to_le_bytes(number));
    }
    bytes.extend([5; 32]);
    bytes.extend((1 + u32::from(word)).to_le_bytes());
    for (field, column) in &list.fields {
        let names = matches!(
            plan.types[column.ty.ty.0 as usize],
            TypeDef::Reference { .. }
        );
        if names || word {
            bytes.extend(field.0.to_le_bytes());
            bytes.extend(if names {
                note
            } else {
                &[4, 1, 0, 0, 0, b'w', 0]
            });
        }
    }
    bytes
}

/// The page as a new session of the second person gets it. Positions and
/// identifiers differ between sessions.
async fn new_page(app: &Harness) -> FirstMessage {
    let mut first = app.first(2).await;
    first.positions = Positions::default();
    first.dictionaries.identifiers.fill(0);
    first
}

/// A tab can state any reference, in a field and in a list. A note that somebody
/// else removed or that never was gets the answer of a note that is there and that
/// the person may not read. A stored value that names the note counts only for who
/// can read that value. The note that the person has shows that the message carries
/// the reference.
#[tokio::test]
async fn a_tab_gets_one_answer_for_a_hidden_and_for_an_absent_row() {
    const STORES: &str = "s.picks.push({ word: held.word, note: held.note });";
    const READS: &str = "s.notes.push({ text: `${held.word}${held.note === undefined}` });";
    const COMPARES: &str =
        r#"s.notes.push({ text: s.notes.includes(held.note) ? "one" : "none" });"#;
    let answer = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;
    let owner = format!("{:?}", socket::key(1).did().to_string());
    // The button of the first person that stores a value which names the note, and
    // how many of their stored rows the second person sees then.
    let forms = [
        (STORES, "", 0),
        (STORES, "Name", 0),
        (STORES, "Half", 1),
        (STORES, "Share", 1),
        (READS, "Name", 0),
        (READS, "Half", 1),
        (COMPARES, "Name", 0),
        (COMPARES, "Half", 1),
    ];
    for (choose, held) in [
        (r#"s.pair = { word: "pair", note };"#, "s.pair"),
        (r#"s.lines.push({ word: "line", note });"#, "s.lines.at(0)"),
    ] {
        for (using, naming, seen) in forms {
            let using = format!("const held = {held}; if (held !== undefined) {{ {using} }}");
            let source = OWN_NOTES.replace("CHOOSE", choose).replace("USE", &using);
            let source = source.replace("OWNER", &owner);
            for (answer, server) in [("", "engine"), (answer, "directory")] {
                let when = format!("{server}, {using}, {naming:?}");
                let plan = compile(&source.replace("ANSWER", answer));
                let mut app = Harness::everyone_writes(plan.clone(), &[1, 2]).await;
                // The first person keeps a note, whatever happens to the other.
                for person in [0, 0, 1] {
                    fire(&mut app, person, "Write").await;
                }
                if !naming.is_empty() {
                    let named = app.fire(0, click(naming).nth(0)).await.outcome;
                    assert!(matches!(named, Some(Outcome::Committed { .. })), "{when}");
                    assert_eq!(texts(app.view(0), "em").len(), 1, "{when}");
                }
                assert_eq!(texts(app.view(1), "em").len(), seen, "{when}");
                let mine = named_note(&fire(&mut app, 1, "Share").await.submission);
                app.fire(1, gesture("Choose")).await;
                // This message waits until the note is to go.
                let drop = app.submit(0, click("Drop").nth(0));
                let theirs = named_note(&drop);
                let mut never = theirs.clone();
                never[36] ^= 1;
                let mut drop = Some(drop);
                let mut answers = vec![];
                for (row, note) in [
                    ("there", &theirs),
                    ("never", &never),
                    ("removed", &theirs),
                    ("own", &mine),
                ] {
                    if row == "removed" {
                        let before = new_page(&app).await;
                        let dropped = app.settle(drop.take().unwrap()).await.outcome;
                        assert!(matches!(dropped, Some(Outcome::Committed { .. })), "{when}");
                        assert_eq!(new_page(&app).await, before, "{when}");
                    }
                    let mut sent = app.submit(1, gesture("Use"));
                    let values = &mut sent.event.as_mut().unwrap().session_values;
                    if held == "s.pair" {
                        let at = values.windows(37).position(|part| part == mine).unwrap();
                        values[at..at + 37].copy_from_slice(note);
                    } else {
                        // The page leaves out a list with a private reference.
                        assert!(values.is_empty());
                        *values = line(&plan, note, using.contains("held.word"));
                    }
                    let before = texts(app.view(1), "p").len();
                    let refused = match app.settle(sent).await.outcome.unwrap() {
                        Outcome::Refused { reason } => Some(reason),
                        _ => None,
                    };
                    answers.push((refused, texts(app.view(1), "p").len() - before));
                }
                let [there, never, removed, own] = &answers[..] else {
                    unreachable!()
                };
                assert_eq!(there, removed, "{when}");
                // The second person can read the reference in a shared row.
                if naming != "Share" {
                    assert_eq!(there, never, "{when}");
                }
                assert_eq!(own.0, None, "{when}");
                if using.contains(STORES) {
                    assert_ne!(never, own, "{when}");
                }
                app.shutdown().await;
            }
        }
    }
}

/// The page draws the notes, or only rows that name them.
const LISTS: [&str; 2] = [
    "{listWithSkip(s.notes).map((note) => <p>
      <button onClick={() => opened({ note })}>Open</button>
      <button onClick={() => dropped({ note })}>Drop</button>
      <button onClick={() => pinned({ note })}>Pin</button>
    </p>)}",
    "{s.pins.map(({ note }) => note === undefined ? null : <p>
      <button onClick={() => opened({ note })}>Open</button>
      <button onClick={() => dropped({ note })}>Drop</button>
    </p>)}",
];

const ANSWER: &str = r#"<h2>{generateText({ prompt: "" }).result ?? "idle"}</h2>"#;

const OPEN: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, generateText,
  handler, listWithSkip, pattern, type PatternState, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface Note { text: string }
interface Open { FIELD }
interface State {
  opens: Default<Open[], []>;
  kept: Default<Open[], []>;
  words: Default<{ word: string }[], []>;
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;
  pins: PerUser<Confidential<Default<{ note?: Note }[], []>, Own>>;
}
const write = handler<{ text: Confidential<string, Own> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
const pin = handler<{ note: Note }, State>(({ note }, s) => { s.pins.push({ note }); });
const open = handler<{ note: Note }, State>(({ note }, s) => { s.opens.push({ GIVEN }); });
const drop = handler<{ note: Note }, State>(({ note }, s) => { s.notes.remove(note); });
const keep = handler<{ FIELD }, State>(({ NAME }, s) => { s.kept.push({ NAME }); });
const look = handler<void, State>((_, s) => {
  s.words.push({ word: s.opens.map((open) => LOOK).join() });
});
LINE
export default pattern((s: PatternState<State>) => {
  const send = write(s); const opened = open(s); const dropped = drop(s); const again = keep(s); const pinned = pin(s);
  return { [UI]: <main>
    <button onClick={() => send({ text: "milk" })}>Write</button>
    <button onClick={look(s)}>Look</button>
    LIST
    {s.opens.map((open) => <section>SHOWN
      <button onClick={() => again({ NAME: open.NAME })}>Keep</button></section>)}
    {s.words.map((entry) => <i>{entry.word}</i>)}
    <h3>{s.kept.length}</h3>
    ANSWER
  </main> };
});"#;

/// Presses the first button with this text, which has to work.
async fn press(app: &mut Harness, person: usize, text: &str) {
    let outcome = app.fire(person, click(text).nth(0)).await.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{text}: {outcome:?}"
    );
}

/// A button hands the reference to a private row to a handler, and the handler can
/// store it in a public field. Whoever may not know the row reads the field like one
/// whose row was removed: in a new page, in an open one, through a drawn pattern, in
/// a handler, and when they hand it on. Whoever has the row sees it.
#[tokio::test]
async fn a_field_that_names_a_hidden_row_reads_like_one_whose_row_was_removed() {
    let line = |field: &str, shown: &str| {
        format!(
            "const Line = pattern((s: PatternState<{{ {field} }}>) => ({{ [UI]: <b>{shown}</b> }}));"
        )
    };
    let word = |note: &str| format!(r#"{note} === undefined ? "none" : "some""#);
    // The field, what the button puts there, what the page draws and what it shows
    // for a row that the person has and for one that they do not have.
    let forms = [
        (
            "note?: Note",
            "note",
            format!("<b>{{{}}}</b>", word("open.note")),
            ["some", "none"],
        ),
        (
            "note?: Note",
            "note",
            r#"<b>{open.note?.text ?? "none"}</b>"#.into(),
            ["milk", "none"],
        ),
        (
            "note?: Note",
            "note",
            "<Line note={open.note} />".into(),
            ["some", "none"],
        ),
        (
            "note: Note",
            "note",
            "<b>{open.note.text}</b>".into(),
            ["milk", ""],
        ),
        (
            "note: Note",
            "note",
            "<Line note={open.note} />".into(),
            ["milk", ""],
        ),
        (
            "note: Note",
            "note",
            r#"<b>{s.opens.some((o) => o.note === open.note) ? "one" : "none"}</b>"#.into(),
            ["one", "one"],
        ),
        (
            "notes: Note[]",
            "notes: [note]",
            "<b>{open.notes.length}</b>".into(),
            ["1", "0"],
        ),
        (
            "notes: Note[]",
            "notes: [note]",
            "<b>{open.notes.map((n) => n.text).join()}</b>".into(),
            ["milk", ""],
        ),
    ];
    let mut wrong = vec![];
    for (field, given, shown, [has, not]) in forms {
        let name = field.split([':', '?']).next().unwrap();
        let line = match (shown.contains("<Line"), field) {
            (false, _) => String::new(),
            (_, "note: Note") => line(field, "{s.note.text}"),
            _ => line(field, &format!("{{{}}}", word("s.note"))),
        };
        let look = match field {
            "note?: Note" => word("open.note"),
            "note: Note" => r#"s.opens.some((o) => o.note === open.note) ? "one" : "none""#.into(),
            _ => "`${open.notes.length}`".into(),
        };
        let source = OPEN
            .replace("SHOWN", &shown)
            .replace("LINE", &line)
            .replace("LOOK", &look)
            .replace("GIVEN", given)
            .replace("FIELD", field)
            .replace("NAME", name);
        let servers = [("", "engine"), (ANSWER, "directory")];
        for ((answer, server), list) in servers.into_iter().flat_map(|s| LISTS.map(|l| (s, l))) {
            let when = format!("{server}, {field}, {shown}, {list}");
            let source = source.replace("ANSWER", answer);
            let [first, source] = [LISTS[0], list].map(|list| source.replace("LIST", list));
            let local = tokio::task::LocalSet::new();
            let run = local.spawn_local(async move {
                let plan = compile(&first);
                let lock = plan.updated_lock.clone();
                let app = Harness::everyone_writes(plan, &[1, 2]).await;
                // The edit is compared with the saved source.
                let space = installed::id(7);
                let (revision, lock) =
                    socket::save_pattern(app.addr, space, &lock, 1, &first).await;
                let mut app = app.restart(compile(&first), &[1, 2]).await;
                for person in [0, 1] {
                    for step in ["Write", "Pin", "Open"] {
                        press(&mut app, person, step).await;
                    }
                }
                if source != first {
                    app.edit(&source, lock, revision).await;
                }
                sees(&app, 0, "b", &[has, not], "both are there");
                sees(&app, 1, "b", &[not, has], "both are there");
                app.reload(1).await;
                sees(&app, 1, "b", &[not, has], "a new page");
                let before = new_page(&app).await;
                let mut answers = vec![];
                for removed in [false, true] {
                    if removed {
                        let drop = app.fire(0, click("Drop").nth(0)).await;
                        assert!(matches!(drop.outcome, Some(Outcome::Committed { .. })));
                        assert_eq!(drop.broadcasts, 0, "a frame says that a row was removed");
                        sees(&app, 0, "b", &[not, not], "one was removed");
                        sees(&app, 1, "b", &[not, has], "one was removed");
                    }
                    let seen = (texts(app.view(1), "b"), texts(app.view(1), "section"));
                    let page = new_page(&app).await;
                    let keep = app.fire(1, click("Keep").nth(0)).await;
                    let event = keep.submission.event.unwrap();
                    let event = (event.arguments, event.session_values, event.evidence);
                    let refused = match keep.outcome.unwrap() {
                        Outcome::Refused { reason } => Some(reason),
                        _ => None,
                    };
                    press(&mut app, 1, "Look").await;
                    let word = texts(app.view(1), "i").pop();
                    answers.push((seen, page, event, refused, word));
                }
                assert_eq!(answers[0].1, before);
                assert_eq!(answers[0].0, answers[1].0, "the open page");
                assert_eq!(answers[0].2, answers[1].2, "the event");
                assert_eq!(answers[0].3, answers[1].3, "the answer");
                assert_eq!(answers[0].4, answers[1].4, "the handler");
                app.shutdown().await;
            });
            if let Err(error) = local.run_until(run).await {
                let error = error.into_panic();
                let text = error.downcast_ref::<String>().cloned().unwrap_or_default();
                wrong.push(format!("{when}: {text}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// The text of a note can be private although everybody may know of the note. The
/// field then names it for everybody.
#[tokio::test]
async fn a_field_names_a_row_whose_text_is_private() {
    const LIST: &str = "notes: AllowListingSkip<Confidential<Default<Note[], []>, Own>>;";
    let owner = socket::key(1).did().to_string();
    let source = OPEN
        .replace(
            "interface Note { text: string }",
            "interface Note { text: Confidential<string, Own> }",
        )
        .replace(
            "handler<{ text: Confidential<string, Own> }",
            "handler<{ text: string }",
        )
        .replace(LIST, "notes: Default<Note[], []>;")
        .replace("subject: CurrentPrincipal", &format!("subject: {owner:?}"))
        .replace("type CurrentPrincipal, ", "")
        .replace("listWithSkip(s.notes)", "s.notes")
        .replace(
            "LIST",
            &LISTS[0].replace("listWithSkip(s.notes)", "s.notes"),
        )
        .replace(
            "SHOWN",
            r#"<b>{open.note === undefined ? "none" : "some"}</b>"#,
        )
        .replace("LOOK", r#"open.note === undefined ? "none" : "some""#)
        .replace("LINE", "")
        .replace("GIVEN", "note")
        .replace("FIELD", "note?: Note")
        .replace("NAME", "note");
    for answer in ["", ANSWER] {
        let source = source.replace("ANSWER", answer);
        let mut app = Harness::everyone_writes(compile(&source), &[1, 2]).await;
        for (step, shown) in [
            ("Write", None),
            ("Open", Some("some")),
            ("Drop", Some("none")),
        ] {
            press(&mut app, 0, step).await;
            for person in [0, 1] {
                let shown = shown.as_slice();
                sees(&app, person, "b", shown, step);
                app.reload(person).await;
                sees(&app, person, "b", shown, step);
            }
        }
        app.shutdown().await;
    }
}

/// A row that a press just made is there for its page, so a choice of it shows at
/// once. If the server refuses that press, there was no such row.
#[tokio::test]
async fn a_page_shows_the_choice_of_a_new_row_before_any_answer() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Note { text: string }
interface State { notes: Default<Note[], []>; closed: Default<boolean, false>; chosen?: PerSession<Note> }
const write = handler<void, State>((_, s) => {
  if (s.closed) throw new Error("closed");
  s.notes.push({ text: "note" });
});
const close = handler<void, State>((_, s) => { s.closed = true; });
const choose = handler<{ note: Note }, State>(({ note }, s) => { s.chosen = note; });
export default pattern((s: PatternState<State>) => {
  const chosen = choose(s);
  return { [UI]: <main>
    <button onClick={write(s)}>Write</button><button onClick={close(s)}>Close</button>
    <b>SHOWN</b>
    {s.notes.map((note) => <p>{note.text} <button onClick={() => chosen({ note })}>Choose</button></p>)}
  </main> };
});"#;
    for (shown, chosen) in [
        (r#"{s.chosen === undefined ? "none" : "one"}"#, "one"),
        (r#"{s.chosen?.text ?? "none"}"#, "note"),
    ] {
        for closed in [false, true] {
            let when = format!("{shown} {closed}");
            let page = source.replace("SHOWN", shown);
            let mut app = Harness::everyone_writes(compile(&page), &[1, 2]).await;
            let written = app.submit(0, click("Write"));
            assert_eq!(texts(&written.predicted, "b"), ["none"], "{when}");
            let pressed = app.submit(0, click("Choose"));
            assert_eq!(texts(&pressed.predicted, "b"), [chosen], "{when}");
            if closed {
                app.fire(1, click("Close")).await;
            }
            app.settle(written).await;
            app.settle(pressed).await;
            let expected = if closed { "none" } else { chosen };
            sees(&app, 0, "b", &[expected], &when);
            sees(&app, 1, "b", &["none"], &when);
            app.shutdown().await;
        }
    }
}

/// Only the server can run the handlers that change the list, so the page draws the
/// choice at once for no other reason than the choice itself.
#[tokio::test]
async fn a_page_shows_a_choice_before_the_answer_and_its_end_after_a_removal() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Note { text: string }
interface State { notes: Default<Note[], []>; chosen?: PerSession<Note> }
const write = handler<void, State>((_, s) => {
  if (s.notes.at(0) === undefined) s.notes.push({ text: "note" });
});
const drop = handler<void, State>((_, s) => {
  const first = s.notes.at(0);
  if (first !== undefined) s.notes.remove(first);
});
const choose = handler<{ note: Note }, State>(({ note }, s) => { s.chosen = note; });
export default pattern((s: PatternState<State>) => {
  const chosen = choose(s);
  return { [UI]: <main>
    <button onClick={write(s)}>Write</button><button onClick={drop(s)}>Drop</button>
    <b>{s.chosen === undefined ? "none" : "one"}</b>
    {s.notes.map((note) => <p>{note.text} <button onClick={() => chosen({ note })}>Choose</button></p>)}
  </main> };
});"#;
    let mut app = Harness::everyone_writes(compile(source), &[1, 2]).await;
    fire(&mut app, 0, "Write").await;
    let pressed = app.submit(0, click("Choose"));
    assert_eq!(texts(&pressed.predicted, "b"), ["one"]);
    app.settle(pressed).await;
    sees(&app, 0, "b", &["one"], "chosen");
    fire(&mut app, 1, "Drop").await;
    sees(&app, 0, "b", &["none"], "removed");
    app.shutdown().await;
}
