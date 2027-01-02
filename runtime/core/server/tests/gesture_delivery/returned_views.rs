//! Pages with a view that only the server can draw for a while.

use super::{given_inputs::Made, looked_up_values::with_instances, *};

const PAGE: &str = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface State { names: Default<{ name: string }[], []> }
const add = handler<void, State>((_, s) => { s.names.push({ name: "Ada" }); });
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 50; i++) s.names.push({ name: "Bo" });
});
const trim = handler<void, State>((_, s) => {
  for (const name of s.names.filter((n) => n.name === "Bo")) s.names.remove(name);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={fill(s)}>Fill</button>
  <button onClick={trim(s)}>Trim</button>
  {s.names.map((n) => <i>{n.name}</i>)}<b>{s.names.length}</b>
</main> }));"#;

/// Opens the page for two people, evaluated by the engine and, as the page of
/// another instance with a list of instances, by the directory.
async fn pages(source: &str) -> [Harness; 2] {
    let main = Harness::everyone_writes(compile(source), &[1, 2]).await;
    [main, Made::of(&with_instances(source), &[]).await.app]
}

/// Presses a button and returns the number of names on the page before the
/// answer. Afterwards both people see the same number.
async fn press(app: &mut Harness, button: &str) -> usize {
    let pressed = app.submit(0, click(button));
    let early = count(&pressed.predicted);
    let answer = app.settle(pressed).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    let now = count(app.view(0));
    app.wait(1, |view| view.one("b").text == now.to_string())
        .await;
    assert_eq!(count(app.view(1)), now);
    early
}

fn count(view: &gesture::View) -> usize {
    let names = texts(view, "i").len();
    assert_eq!(view.one("b").text, names.to_string());
    names
}

/// The page gets no list of more than 50 rows.
#[tokio::test]
async fn a_page_draws_a_view_again_once_its_list_is_short() {
    for mut app in pages(PAGE).await {
        for names in [0, 3] {
            assert_eq!(press(&mut app, "Add").await, names + 1);
            press(&mut app, "Fill").await;
            assert_eq!(press(&mut app, "Add").await, names + 51);
            press(&mut app, "Trim").await;
            assert_eq!(press(&mut app, "Add").await, names + 3);
        }
        app.shutdown().await;
    }
}

/// An older page cannot drop a view that came finished.
#[tokio::test]
async fn an_older_page_keeps_a_view_that_came_finished() {
    for mut app in pages(PAGE).await {
        app.reopen_with(&["base", "computed-views", "computed-links"])
            .await;
        assert_eq!(press(&mut app, "Add").await, 1);
        press(&mut app, "Fill").await;
        press(&mut app, "Trim").await;
        for names in [1, 2] {
            assert_eq!(press(&mut app, "Add").await, names);
        }
        app.shutdown().await;
    }
}

/// Only the first person may read the notes. `chosen` belongs to a tab.
const NOTES: &str = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface State {
  notes: Default<{ text: Confidential<string, Owner> }[], []>;
  chosen: PerSession<Default<boolean, false>>;
}
const add = handler<void, State>((_, s) => { s.notes.push({ text: "a secret" }); });
const clear = handler<void, State>((_, s) => { for (const note of s.notes) s.notes.remove(note); });
const pick = handler<void, State>((_, s) => { s.chosen = !s.chosen; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={clear(s)}>Clear</button>
  <button onClick={pick(s)}>Pick</button><b>{s.chosen ? s.notes.length + 1 : 0}</b>
</main> }));"#;

/// The second person gets the list only while it has no row that they may not
/// read.
#[tokio::test]
async fn a_page_draws_a_view_again_once_no_row_is_withheld() {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    for mut app in pages(&NOTES.replace("OWNER", &owner)).await {
        for (button, rows, at_once) in [
            ("Add", 1, false),
            ("Add", 2, false),
            ("Clear", 0, true),
            ("Add", 1, false),
            ("Clear", 0, true),
        ] {
            let answer = app.fire(0, click(button)).await;
            assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
            let chosen = (rows + 1).to_string();
            let pressed = app.submit(1, click("Pick"));
            assert_eq!(
                app.view(1).one("b").text == chosen,
                at_once,
                "{button} {rows}"
            );
            app.settle(pressed).await;
            app.wait(1, |view| view.one("b").text == chosen).await;
            app.fire(1, click("Pick")).await;
            app.wait(1, |view| view.one("b").text == "0").await;
        }
        assert!(app.received(0, "a secret") && !app.received(1, "a secret"));
        app.shutdown().await;
    }
}
