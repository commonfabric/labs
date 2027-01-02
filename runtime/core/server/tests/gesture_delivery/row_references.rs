//! Changes on a page whose state refers to a row.

use super::{given_inputs::Made, *};

const PAGE: &str = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Topic { title: string }
interface State {
  topics: Default<Topic[], []>; notes: Default<{ text: string }[], []>; chosen?: Topic;
}
const open = handler<void, State>((_, s) => { s.topics.push({ title: "First" }); });
const choose = handler<{ topic: Topic }, State>(({ topic }, s) => { s.chosen = topic; });
const note = handler<void, State>((_, s) => { s.notes.push({ text: "Milk" }); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={open(s)}>Open</button><button onClick={note(s)}>Note</button>
  {s.topics.map((topic) => <button onClick={() => choose(s)({ topic })}>Choose</button>)}
  {s.notes.map((note) => <em>{note.text}</em>)}<i>{s.chosen?.title}</i>
</main> }));"#;

#[tokio::test]
async fn a_page_keeps_the_row_that_its_state_refers_to_while_a_list_changes() {
    let mut app = Harness::install(compile(PAGE), &[1, 2]).await;
    for button in ["Open", "Note", "Choose", "Note", "Note"] {
        let answer = app.fire(0, click(button)).await;
        assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
    }
    for person in [0, 1] {
        assert_eq!(texts(app.view(person), "em"), ["Milk"; 3]);
        assert_eq!(app.view(person).one("i").text, "First");
    }
    app.shutdown().await;
}

/// Photos that refer to a stop. `open` and `kept` do so for the tab and the person.
const PHOTOS: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI,
} from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Photo { caption: string; stop: Stop; also?: Stop }
interface State {
  stops: Default<Stop[], []>; photos: Default<Photo[], []>; first?: Stop;
  kept?: PerUser<Stop>; open?: PerSession<Stop>;
}
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const photo = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop === undefined) return;
  s.photos.push({ caption: "Boats", stop, also: stop });
  s.first = stop;
  s.kept = stop;
});
const show = handler<void, State>((_, s) => { s.open = s.stops.at(0); });
const rename = handler<void, State>((_, s) => { for (const photo of s.photos) photo.caption = "Ships"; });
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={photo(s)}>Photo</button>
  <button onClick={show(s)}>Show</button><button onClick={rename(s)}>Rename</button>
  <button onClick={remove(s)}>Remove</button>
  <b>{s.stops.length}</b><b>{s.photos.filter((photo) => photo.also !== undefined).length}</b>
  {s.photos.map((photo) => <p><i>{photo.caption}</i><i>{photo.stop.name}</i>
    <i>{photo.also?.name ?? "none"}</i></p>)}
  <em>{s.first?.name ?? "none"}</em><em>{s.kept?.name ?? "none"}</em><em>{s.open?.name ?? "none"}</em>
</main> }));"#;

#[tokio::test]
async fn a_page_that_computes_a_list_shows_that_a_row_of_another_list_was_removed() {
    let plan = compile(PHOTOS);
    let pages = [
        Harness::everyone_writes(plan, &[1, 2]).await,
        Made::of(PHOTOS, &[]).await.app,
    ];
    let shown = |view: &View| ["b", "i", "em"].map(|tag| texts(view, tag).join(" "));
    for (kind, mut app) in pages.into_iter().enumerate() {
        for button in ["Add", "Photo", "Show"] {
            app.fire(0, click(button)).await;
        }
        let before = ["1 1", "Boats Harbor Harbor", "Harbor Harbor Harbor"];
        assert_eq!(shown(app.view(0)), before, "{kind}");
        let pressed = app.submit(0, click("Rename"));
        let renamed = ["1 1", "Ships Harbor Harbor", "Harbor Harbor Harbor"];
        assert_eq!(shown(&pressed.predicted), renamed, "{kind}");
        app.settle(pressed).await;

        app.fire(1, click("Remove")).await;
        let removed = ["0 0", "Ships  none", "none none none"];
        for person in [0, 1] {
            assert_eq!(shown(app.view(person)), removed, "{kind} {person}");
        }
        // The page still has the photo, and computes its list.
        let pressed = app.submit(0, click("Add"));
        let added = ["1 0", "Ships  none", "none none none"];
        assert_eq!(shown(&pressed.predicted), added, "{kind}");
        app.settle(pressed).await;
        app.reload(0).await;
        assert_eq!(shown(app.view(0)), added, "{kind}");
        app.shutdown().await;
    }
}
