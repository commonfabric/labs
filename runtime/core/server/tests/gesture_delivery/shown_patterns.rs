//! Presses on a page that shows its rows with another pattern.

use super::{given_inputs::Made, *};

/// A list of tasks. `SHOWN` shows them with `PATTERNS`.
const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerSession,
  UI, type Verb, type WishINSTANCE
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface Task { title: string; done: Default<boolean, false>; note: NOTE }
interface State {
  tasks: Default<Task[], []>; words: Default<string[], []>; said: Default<string, "">; CARDS
}
const add = handler<void, State>((_, s) => {
  s.tasks.push({ title: "task " + String(s.tasks.length + 1), note: "a note" });
});
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 50; i++) s.tasks.push({ title: "more", note: "" });
});
const turn = handler<{ task: Task }, State>(({ task }) => { task.done = !task.done; });
PATTERNS
export default pattern((s: PatternState<State>) => { const turns = turn(s); return { [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={fill(s)}>Fill</button>
  SHOWNLIST
</main> }; });"#;

const CARD: &str = r#"
const Card = pattern((s: PatternState<{ title: string; done: boolean }>) => ({
  [UI]: <b>{s.title}{s.done ? " is done" : ""}</b>,
}));"#;

const OUTER: &str = r#"
const Outer = pattern((s: PatternState<{ title: string; done: boolean }>) => ({
  [UI]: <em><Card title={s.title} done={s.done}/></em>,
}));"#;

const WHOLE: &str = r#"
const Whole = pattern((s: PatternState<{ task: Task }>) => ({
  [UI]: <b>{s.task.title}{s.task.done ? " is done" : ""}</b>,
}));"#;

/// A pattern with a value of the tab.
const FOLD: &str = r#"
interface Open { open: PerSession<Default<boolean, false>> }
const open = handler<void, Open>((_, s) => { s.open = !s.open; });
const Fold = pattern((s: PatternState<Open & { title: string }>) => ({
  [UI]: <b>{s.title}{s.open ? " is open" : ""}<button onClick={open(s)}>Open</button></b>,
}));"#;

/// A pattern around a pattern with a value of the tab.
const FRAME: &str = r#"
const Frame = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <em><Fold title={s.title}/></em>,
}));"#;

/// A pattern with a button for a handler of the page.
const TURNER: &str = r#"
const Turner = pattern((s: PatternState<{ task: Task; title: string; done: boolean; onTurn: Verb<{ task: Task }> }>) => ({
  [UI]: <b>{s.title}{s.done ? " is done" : ""}
    <button onClick={() => s.onTurn({ task: s.task })}>Turn</button></b>,
}));"#;

/// A pattern with a handler of its own.
const FLIPPER: &str = r#"
const flip = handler<{ task: Task }, {}>(({ task }) => { task.done = !task.done; });
const Flipper = pattern((s: PatternState<{ task: Task; title: string; done: boolean }>) => ({
  [UI]: <b>{s.title}{s.done ? " is done" : ""}
    <button onClick={() => flip(s)({ task: s.task })}>Turn</button></b>,
}));"#;

/// A pattern for one word of a field, with a button for a handler of the page.
const SPEAKER: &str = r#"
const write = handler<void, State>((_, s) => { s.words = ["one", "two"]; });
const say = handler<{ word: string }, State>(({ word }, s) => { s.said = word; });
const Speaker = pattern((s: PatternState<{ word: string; onSay: Verb<{ word: string }> }>) => ({
  [UI]: <button onClick={() => s.onSay({ word: s.word })}>{s.word}</button>,
}));"#;

/// A pattern that adds to a list which the page gives it.
const ADDER: &str = r#"
const push = handler<void, { tasks: Task[] }>((_, s) => { s.tasks.push({ title: "new", note: "" }); });
const Adder = pattern((s: PatternState<{ tasks: Task[] }>) => ({
  [UI]: <b>{s.tasks.length}<button onClick={push(s)}>Push</button></b>,
}));"#;

/// A pattern that looks up a value in the Home of the person.
const ASKER: &str = r#"
const Asker = pattern((s: PatternState<{ name?: Wish<string, "home", "title"> }>) => ({
  [UI]: <b>{s.name ?? "nobody"}</b>,
}));"#;

/// A pattern with a text field for its own handler.
const EDITOR: &str = r#"
const rename = handler<{ task: Task; title: string }, {}>(({ task, title }) => { task.title = title; });
const Editor = pattern((s: PatternState<{ task: Task; title: string }>) => ({
  [UI]: <b>{s.title}<cf-input value={s.title}
    oncf-input={(e) => rename(s)({ task: s.task, title: e.detail.value })}/></b>,
}));"#;

/// The button of the page beside each task.
const TURN: &str = "<button onClick={() => turns({ task })}>Turn</button>";

/// Shows each task of the page.
fn each(shown: &str) -> String {
    format!("{{s.tasks.map((task) => <p>{shown}</p>)}}")
}

/// Opens the page for two people, evaluated by the engine and, as the page of
/// another instance with a list of instances, by the directory. Only the first
/// person may read a note if `note` is `PRIVATE`.
async fn pages(patterns: &[&str], shown: &str, note: &str) -> [Harness; 2] {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let source = PAGE
        .replace("PATTERNS", &patterns.concat())
        .replace("SHOWN", shown)
        .replace("NOTE", note)
        .replace("OWNER", &owner);
    let fill = |import: &str, field: &str, list: &str| {
        let source = source.replace("INSTANCE\n", &format!("{import},\n"));
        source.replace("CARDS", field).replace("LIST", list)
    };
    let engine = fill("", "", "");
    let directory = fill(
        ", type InstanceRef",
        "cards: Default<{ card: InstanceRef<{ title: string }> }[], []>",
        "{s.cards.map((c) => <i>{c.card.title}</i>)}",
    );
    [
        Harness::everyone_writes(compile(&engine), &[1, 2]).await,
        Made::of(&directory, &[]).await.app,
    ]
}

const PRIVATE: &str = "Confidential<string, Owner>";

/// The tasks on a page, without the texts of their buttons.
fn tasks(app: &Harness, person: usize) -> Vec<String> {
    tasks_in(app.view(person))
}

fn tasks_in(view: &View) -> Vec<String> {
    let texts = texts(view, "b");
    let texts = texts.iter().map(|text| text.replace("Open", ""));
    texts.map(|text| text.replace("Turn", "")).collect()
}

/// Presses a button as the first person. The page shows the tasks before the
/// answer, and both people see them after it.
async fn press(app: &mut Harness, gesture: Gesture<'_>, shown: &[&str]) {
    let pressed = app.submit(0, gesture);
    assert_eq!(tasks(app, 0), shown);
    let answer = app.settle(pressed).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    for person in [0, 1] {
        assert_eq!(tasks(app, person), shown);
    }
}

#[tokio::test]
async fn a_press_changes_a_task_that_a_pattern_shows_at_once() {
    for (patterns, shown) in [
        (&[CARD][..], "<Card title={task.title} done={task.done}/>"),
        (
            &[CARD, OUTER],
            "<Outer title={task.title} done={task.done}/>",
        ),
        (
            &[CARD],
            r#"<Card title={task.title + ""} done={task.done}/>"#,
        ),
        (&[WHOLE], "<Whole task={task}/>"),
        (
            &[CARD],
            r#"{task.done ? <Card title={task.title} done={true}/> : <b>{task.title}</b>}"#,
        ),
    ] {
        for mut app in pages(patterns, &each(&format!("{shown}{TURN}")), "string").await {
            press(&mut app, click("Add"), &["task 1"]).await;
            press(&mut app, click("Add"), &["task 1", "task 2"]).await;
            press(
                &mut app,
                click("Turn").nth(1),
                &["task 1", "task 2 is done"],
            )
            .await;
            press(&mut app, click("Turn").nth(1), &["task 1", "task 2"]).await;
            app.shutdown().await;
        }
    }
}

/// The button in the pattern calls the handler of the page.
#[tokio::test]
async fn a_press_in_a_pattern_changes_the_task_that_it_shows_at_once() {
    let shown = "<Turner task={task} title={task.title} done={task.done} onTurn={turns}/>";
    for mut app in pages(&[TURNER], &each(shown), "string").await {
        press(&mut app, click("Add"), &["task 1"]).await;
        press(&mut app, click("Add"), &["task 1", "task 2"]).await;
        press(
            &mut app,
            click("Turn").nth(1),
            &["task 1", "task 2 is done"],
        )
        .await;
        press(
            &mut app,
            click("Turn").nth(0),
            &["task 1 is done", "task 2 is done"],
        )
        .await;
        let added = app.submit(0, click("Add"));
        let turned = app.submit(0, click("Turn").nth(2));
        let shown = ["task 1 is done", "task 2 is done", "task 3 is done"];
        assert_eq!(tasks(&app, 0), shown);
        for event in [added, turned] {
            let outcome = app.settle(event).await.outcome;
            assert!(
                matches!(outcome, Some(Outcome::Committed { .. })),
                "{outcome:?}"
            );
        }
        assert_eq!([tasks(&app, 0), tasks(&app, 1)], [shown, shown]);
        app.shutdown().await;
    }
}

/// The handler belongs to the pattern, so the page shows its result with the
/// answer. The second press of each round names a task that the server has not
/// saved yet.
#[tokio::test]
async fn a_pattern_that_shows_a_task_can_change_it_with_its_own_handler() {
    let shown = "<Flipper task={task} title={task.title} done={task.done}/>";
    for mut app in pages(&[FLIPPER], &each(shown), "string").await {
        for expected in [
            &["task 1 is done"][..],
            &["task 1 is done", "task 2 is done"],
        ] {
            let added = app.submit(0, click("Add"));
            let turned = app.submit(0, click("Turn").nth(expected.len() - 1));
            for event in [added, turned] {
                let answer = app.settle(event).await;
                let outcome = answer.outcome;
                assert!(
                    matches!(outcome, Some(Outcome::Committed { .. })),
                    "{outcome:?}"
                );
            }
            for person in [0, 1] {
                assert_eq!(tasks(&app, person), expected);
            }
        }
        app.shutdown().await;
    }
}

/// The server does not know the new task yet, so the text waits for it.
#[tokio::test]
async fn a_person_can_type_in_a_pattern_for_a_task_that_is_not_saved() {
    let shown = "<Editor task={task} title={task.title}/>";
    for mut app in pages(&[EDITOR], &each(shown), "string").await {
        let added = app.submit(0, click("Add"));
        assert_eq!(tasks(&app, 0), ["task 1"]);
        let type_ = |text| on("cf-input", "cf-input", json!({ "value": text }));
        let first = app.submit(0, type_("a"));
        let second = app.submit(0, type_("ab"));
        for event in [added, first, second] {
            let outcome = app.settle(event).await.outcome;
            assert!(
                matches!(outcome, Some(Outcome::Committed { .. })),
                "{outcome:?}"
            );
        }
        assert_eq!([tasks(&app, 0), tasks(&app, 1)], [["ab"], ["ab"]]);
        app.shutdown().await;
    }
}

/// A tab keeps its own values and its elements in the pattern that shows a task,
/// also for a task that the server does not know yet.
#[tokio::test]
async fn a_pattern_keeps_the_values_of_the_tab_when_its_task_is_saved() {
    for (patterns, shown) in [
        (&[FOLD][..], "<Fold title={task.title}/>"),
        (&[FOLD, FRAME], "<Frame title={task.title}/>"),
    ] {
        for mut app in pages(patterns, &each(shown), "string").await {
            press(&mut app, click("Add"), &["task 1"]).await;
            let added = app.submit(0, click("Add"));
            assert_eq!(tasks(&app, 0), ["task 1", "task 2"]);
            app.submit(0, click("Open").nth(1));
            assert_eq!(tasks(&app, 0), ["task 1", "task 2 is open"]);
            assert!(app.commands_hold(0, "task 2"));
            app.settle(added).await;
            assert!(!app.commands_hold(0, "task 2"));
            assert_eq!(tasks(&app, 0), ["task 1", "task 2 is open"]);
            assert_eq!(tasks(&app, 1), ["task 1", "task 2"]);
            app.submit(0, click("Open").nth(1));
            assert_eq!(tasks(&app, 0), ["task 1", "task 2"]);
            app.shutdown().await;
        }
    }
}

/// The server draws the patterns of a page if one of them needs it, with those that
/// keep values of the tab.
#[tokio::test]
async fn a_pattern_that_needs_the_server_works_beside_one_with_a_value_of_the_tab() {
    for (pattern, shown, before, after) in [
        (ADDER, "<Adder tasks={s.tasks}/>", "0Push", "1Push"),
        (ASKER, "<Asker/>", "nobody", "nobody"),
    ] {
        let shown = format!(r#"<Fold title="a"/>{shown}"#);
        let [main, mut app] = pages(&[FOLD, pattern], &shown, "string").await;
        main.shutdown().await;
        assert_eq!(tasks(&app, 0), ["a", before]);
        app.fire(0, click("Open")).await;
        assert_eq!(tasks(&app, 0), ["a is open", before]);
        if before != after {
            app.fire(0, click("Push")).await;
        }
        assert_eq!(tasks(&app, 0), ["a is open", after]);
        assert_eq!(tasks(&app, 1), ["a", after]);
        app.shutdown().await;
    }
}

/// A page behind a router, which passes on none of what a browser can do, shows the
/// same patterns after each answer.
#[tokio::test]
async fn an_older_page_shows_the_patterns_after_each_answer() {
    for (patterns, shown) in [
        (&[CARD][..], "<Card title={task.title} done={task.done}/>"),
        (&[WHOLE], "<Whole task={task}/>"),
        (
            &[FOLD, FRAME],
            r#"<Frame title={task.title + (task.done ? " is done" : "")}/>"#,
        ),
    ] {
        for mut app in pages(patterns, &each(&format!("{shown}{TURN}")), "string").await {
            app.reopen_older().await;
            for (gesture, shown) in [
                (click("Add"), &["task 1"][..]),
                (click("Add"), &["task 1", "task 2"]),
                (click("Turn").nth(1), &["task 1", "task 2 is done"]),
            ] {
                app.fire(0, gesture).await;
                for person in 0..2 {
                    app.wait(person, |view| {
                        let shown = shown.iter().map(|task| (*task).to_owned());
                        tasks_in(view).into_iter().eq(shown)
                    })
                    .await;
                }
            }
            app.shutdown().await;
        }
    }
}

/// Nobody but the first person may read the notes, so the page of the second
/// person gets the list finished.
#[tokio::test]
async fn a_page_with_a_pattern_gets_no_note_that_the_person_may_not_read() {
    let shown = format!("<Card title={{task.title}} done={{task.done}}/>{TURN}");
    for mut app in pages(&[CARD], &each(&shown), PRIVATE).await {
        press(&mut app, click("Add"), &["task 1"]).await;
        press(&mut app, click("Turn"), &["task 1 is done"]).await;
        assert!(app.received(0, "a note") && !app.received(1, "a note"));
        let turned = app.submit(1, click("Turn"));
        assert_eq!(tasks(&app, 1), ["task 1 is done"]);
        app.settle(turned).await;
        assert_eq!([tasks(&app, 0), tasks(&app, 1)], [["task 1"], ["task 1"]]);
        app.shutdown().await;
    }
}

/// The server knows the row of a word by another identifier than the page would
/// give it, so the page gets the list finished.
#[tokio::test]
async fn a_press_in_a_pattern_finds_the_word_that_it_shows() {
    let shown = r#"<button onClick={write(s)}>Write</button>
        {s.words.map((word) => <p><Speaker word={word} onSay={say(s)}/></p>)}
        <b>{"said " + s.said}</b>"#;
    for mut app in pages(&[SPEAKER], shown, "string").await {
        app.fire(0, click("Write")).await;
        press(&mut app, click("two"), &["said two"]).await;
        press(&mut app, click("one"), &["said one"]).await;
        app.shutdown().await;
    }
}

/// The page gets no list of more than 50 rows.
#[tokio::test]
async fn a_long_list_with_a_pattern_comes_finished() {
    let shown = format!("<Card title={{task.title}} done={{task.done}}/>{TURN}");
    for mut app in pages(&[CARD], &each(&shown), "string").await {
        press(&mut app, click("Add"), &["task 1"]).await;
        app.fire(0, click("Fill")).await;
        for person in [0, 1] {
            assert_eq!(tasks(&app, person).len(), 51);
        }
        let turned = app.submit(0, click("Turn").nth(0));
        assert_eq!(tasks(&app, 0)[0], "task 1");
        app.settle(turned).await;
        for person in [0, 1] {
            assert_eq!(tasks(&app, person)[0], "task 1 is done");
        }
        app.shutdown().await;
    }
}
