//! Presses on a page that the directory evaluates, because the page can show
//! other instances.

use super::{
    given_inputs::{Made, number},
    *,
};
use commonfabric_core_store::schema::Value as Stored;

const PAGE: &str = r#"
import {
  type Confidential, type Default, handler, type InstanceRef, pattern, type PatternState,
  type PerSession, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: OWNER }];
interface State {
  cards: Default<{ card: InstanceRef<{ title: string }> }[], []>;
  names: Default<{ name: string; note: NOTE }[], []>;
  step: Default<number, 1>; mine: PerUser<Default<number, 0>>;
  chosen: PerSession<Default<boolean, false>>;
}
const add = handler<void, State>((_, s) => { s.names.push({ name: "Ada", note: "a secret" }); });
const more = handler<void, State>((_, s) => { s.step = s.step + 1; });
const take = handler<void, State>((_, s) => { s.mine = s.mine + s.step; });
const fill = handler<void, State>((_, s) => {
  for (let i = 0; i < 50; i++) s.names.push({ name: "Bo", note: "" });
});
const pick = handler<void, State>((_, s) => { s.chosen = !s.chosen; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <ul>{s.cards.map((c) => <li>{c.card}</li>)}</ul>
  <button onClick={add(s)}>Add</button><button onClick={more(s)}>More</button>
  <button onClick={take(s)}>Take</button><button onClick={pick(s)}>Pick</button>
  <button onClick={fill(s)}>Fill</button>
  VIEW
</main> }));"#;

/// A page with a list that reads one of its rows by a reference too.
const LOOKUP: &str = r#"
import { type Default, handler, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Name { name: string }
interface State {
  cards: Default<{ card: InstanceRef<{ title: string }> }[], []>;
  names: Default<Name[], []>; first?: Name;
}
const add = handler<void, State>((_, s) => { s.names.push({ name: "Ada" }); });
const keep = handler<void, State>((_, s) => { s.first = s.names[0]; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <ul>{s.cards.map((c) => <li>{c.card}</li>)}</ul>
  <button onClick={add(s)}>Add</button><button onClick={keep(s)}>Keep</button>
  {s.names.map((n) => <i>{n.name}</i>)}<b /><p>{s.first?.name ?? ""}</p>
</main> }));"#;

const LIST: &str = "{s.names.map((n) => <i>{n.name}</i>)}<b>{s.names.length}</b>";
const MINE: &str = "<b>{s.mine}</b>";
const CHOICE: &str = "<b>{s.chosen ? s.names.length : 0}</b>";
const CLOSED: &str = "{s.chosen && <p>{s.names.map((n) => <i>{n.name}</i>)}</p>}<b />";
const PUBLIC: &str = "string";

/// Only the first person may read the text.
const PRIVATE: &str = "Confidential<string, Owner>";

async fn open(view: &str, note: &str) -> Made {
    open_with(view, note, &[]).await
}

/// Makes the instance with the values in `given`.
async fn open_with(view: &str, note: &str, given: &[(&str, Stored)]) -> Made {
    Made::of(&page(view, note), given).await
}

fn page(view: &str, note: &str) -> String {
    let owner = format!("{:?}", socket::key(1).did().to_string());
    let page = PAGE.replace("VIEW", view).replace("NOTE", note);
    page.replace("OWNER", &owner)
}

fn names(made: &Made, person: usize) -> usize {
    made.app.view(person).all("i").count()
}

#[tokio::test]
async fn a_list_beside_embedded_instances_shows_a_new_row_at_once() {
    let mut made = open(LIST, PUBLIC).await;
    assert_eq!(made.press(0, "Add").await, ["1", "1"]);
    made.app.shows(1, "1").await;
    assert_eq!(made.press(1, "Add").await, ["2", "2"]);
    made.app.shows(0, "2").await;
    assert_eq!([names(&made, 0), names(&made, 1)], [2, 2]);
    made.app.disconnect(0).await;
    made.press(1, "Add").await;
    made.app.reconnect(0).await;
    assert_eq!(made.press(0, "Add").await, ["4", "4"]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_list_with_a_row_that_the_page_also_looks_up_shows_a_new_row_at_once() {
    let mut made = Made::of(LOOKUP, &[]).await;
    made.press(0, "Add").await;
    made.press(0, "Keep").await;
    assert_eq!(made.app.view(0).one("p").text, "Ada");
    made.app.submit(0, click("Add"));
    assert_eq!(names(&made, 0), 2);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_list_that_a_page_did_not_show_yet_opens_at_once() {
    let instances = "<ul>{s.cards.map((c) => <li>{c.card}</li>)}</ul>";
    let page = page(CLOSED, PUBLIC);
    for page in [page.clone(), page.replace(instances, "")] {
        let mut made = Made::of(&page, &[]).await;
        made.press(0, "Add").await;
        made.app.submit(0, click("Pick"));
        assert_eq!(names(&made, 0), 1, "{page}");
        made.app.shutdown().await;
    }
}

/// The page gets no list of more than 50 rows.
#[tokio::test]
async fn a_list_that_gets_too_long_goes_on_as_a_finished_view() {
    let mut made = open(LIST, PUBLIC).await;
    made.press(0, "Fill").await;
    assert_eq!(made.press(0, "Add").await[1], "51");
    assert_eq!(made.press(0, "Add").await, ["51", "52"]);
    assert_eq!(names(&made, 0), 52);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_press_uses_at_once_a_value_that_the_instance_was_given() {
    let mut made = open_with(MINE, PUBLIC, &[("step", number(3.0))]).await;
    assert_eq!(made.press(0, "Take").await, ["3", "3"]);
    made.app.shutdown().await;
}

#[tokio::test]
async fn a_press_uses_at_once_a_stored_value_that_such_a_page_does_not_show() {
    let mut made = open(MINE, PUBLIC).await;
    assert_eq!(made.press(0, "Take").await, ["1", "1"]);
    made.press(1, "More").await;
    assert_eq!(made.press(0, "Take").await, ["3", "3"]);
    assert_eq!(made.press(1, "Take").await, ["2", "2"]);
    made.app.shutdown().await;
}

/// The second person gets the finished view of the list and not its rows. The
/// view does not have the text.
#[tokio::test]
async fn a_row_with_a_private_text_stays_with_the_directory() {
    let mut made = open(LIST, PRIVATE).await;
    made.press(0, "Add").await;
    made.app.shows(1, "1").await;
    made.press(0, "Add").await;
    made.app.shows(1, "2").await;
    assert_eq!([names(&made, 0), names(&made, 1)], [2, 2]);
    assert!(made.app.received(0, "a secret") && !made.app.received(1, "a secret"));
    made.app.shutdown().await;
}

#[tokio::test]
async fn such_a_page_keeps_the_choice_of_the_tab_when_it_loses_its_rows() {
    for reconnects in [false, true] {
        let mut made = open(CHOICE, PRIVATE).await;
        assert_eq!(made.press(1, "Pick").await, ["0", "0"]);
        if reconnects {
            made.app.disconnect(1).await;
            made.app.reconnect(1).await;
        }
        made.press(0, "Add").await;
        made.app.shows(1, "1").await;
        assert_eq!(made.press(1, "Pick").await[1], "0", "{reconnects}");
        assert!(!made.app.received(1, "a secret"));
        made.app.shutdown().await;
    }
}
