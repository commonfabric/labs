//! Presses on a page with a list that each person has for themselves.

use super::{given_inputs::Made, looked_up_values::with_instances, *};

/// `LIST` declares the tasks.
const PAGE: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, handler, pattern, type PatternState,
  type PerUser, UI,
} from "@commonfabric/pattern-language";
type Own<T> = Confidential<T, readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}]>;
interface Task { title: string; done: Default<boolean, false> }
interface State { tasks: LIST }
const add = handler<void, State>((_, s) => {
  s.tasks.push({ title: "task " + String(s.tasks.length + 1) });
});
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 50; i++) s.tasks.push({ title: "more" });
});
const turn = handler<{ task: Task }, State>(({ task }) => { task.done = !task.done; });
const drop = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={fill(s)}>Fill</button>
  <b>{s.tasks.filter((task) => !task.done).length} open</b>
  {s.tasks.map((task) => <p>{task.title}{task.done ? " is done" : ""}
    <button onClick={() => turn(s)({ task })}>Turn</button>
    <button onClick={() => drop(s)({ task })}>Drop</button></p>)}
</main> }));"#;

const LISTS: [&str; 2] = [
    "PerUser<Default<Task[], []>>",
    "PerUser<Own<Default<Task[], []>>>",
];

/// Opens the page for two people: at the root of its space, as the page of an
/// instance, and as the page of an instance that the directory evaluates.
async fn pages(list: &str) -> [Harness; 3] {
    let source = PAGE.replace("LIST", list);
    [
        Harness::everyone_writes(compile(&source), &[1, 2]).await,
        Made::of(&source, &[]).await.app,
        Made::of(&with_instances(&source), &[]).await.app,
    ]
}

/// The number of open tasks, and the tasks.
fn shown(view: &View) -> Vec<String> {
    let tasks = texts(view, "p").into_iter();
    let tasks = tasks.map(|text| text.replace("TurnDrop", ""));
    texts(view, "b").into_iter().chain(tasks).collect()
}

#[tokio::test]
async fn a_press_changes_a_persons_own_list_at_once() {
    for list in LISTS {
        for (kind, mut app) in pages(list).await.into_iter().enumerate() {
            app.fire(1, click("Add")).await;
            let other = shown(app.view(1));
            assert_eq!(other, ["1 open", "task 1"], "{list} {kind}");
            for (gesture, expected) in [
                (click("Add"), &["1 open", "task 1"][..]),
                (click("Add"), &["2 open", "task 1", "task 2"]),
                (
                    click("Turn").nth(0),
                    &["1 open", "task 1 is done", "task 2"],
                ),
                (click("Drop").nth(0), &["1 open", "task 2"]),
            ] {
                let pressed = app.submit(0, gesture);
                assert_eq!(shown(&pressed.predicted), expected, "{list} {kind}");
                let answer = app.settle(pressed).await;
                assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
                assert_eq!(shown(app.view(0)), expected, "{list} {kind}");
                assert_eq!(shown(app.view(1)), other, "{list} {kind}");
            }
            app.shutdown().await;
        }
    }
}

/// The server counts only the rows of the person.
#[tokio::test]
async fn a_long_list_of_one_person_keeps_no_other_from_a_press() {
    for list in LISTS {
        for (kind, mut app) in pages(list).await.into_iter().enumerate() {
            for _ in 0..2 {
                app.fire(1, click("Fill")).await;
            }
            let pressed = app.submit(0, click("Add"));
            assert_eq!(
                shown(&pressed.predicted),
                ["1 open", "task 1"],
                "{list} {kind}"
            );
            app.settle(pressed).await;
            app.reload(0).await;
            let pressed = app.submit(0, click("Turn"));
            assert_eq!(
                shown(&pressed.predicted),
                ["0 open", "task 1 is done"],
                "{list} {kind}"
            );
            app.settle(pressed).await;

            // The page does not get a long list.
            let before = shown(app.view(1));
            let pressed = app.submit(1, click("Add"));
            assert_eq!(shown(&pressed.predicted), before, "{list} {kind}");
            app.settle(pressed).await;
            app.wait(1, |view| texts(view, "b") == ["101 open"]).await;
            app.shutdown().await;
        }
    }
}
