//! Presses on a page that has links and a title.

use super::{given_inputs::Made, *};

/// `VIEW` shows the state. Everyone may read all of it.
const PAGE: &str = r#"
import {
  type Default, handler, type InstanceRef, pattern, type PatternState, TITLE, UI,
} from "@commonfabric/pattern-language";
interface Entry { text: string; done: Default<boolean, false> }
interface State {
  cards: Default<{ card: InstanceRef<{ title: string }> }[], []>;
  entries: Default<Entry[], []>; address: Default<string, "">; count: Default<number, 0>;
}
const add = handler<void, State>((_, s) => { s.entries.push({ text: "milk" }); });
const finish = handler<{ entry: Entry }, State>(({ entry }) => { entry.done = true; });
const more = handler<void, State>((_, s) => { s.count = s.count + 1; });
const save = handler<{ value: string }, State>(({ value }, s) => { s.address = value; });
const make = handler<void, State>((_, s) => { s.address = `https://example.com/${s.count}`; });
export default pattern((s: PatternState<State>) => ({ [TITLE]: `Page ${s.count}`, [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={more(s)}>More</button>
  <button onClick={make(s)}>Make</button><cf-input oncf-submit={save(s)} />
  INSTANCES
  VIEW
</main> }));"#;

const ENTRIES: &str = r#"{s.entries.map((entry) => <p>
  <a href={entry}>{entry.text}</a>{entry.done ? <em>done</em> : null}
  <button onClick={() => finish(s)({ entry })}>Finish</button>
</p>)}"#;

const ADDRESS: &str = "<p><a href={s.address}>{s.address}</a></p>";

/// The page with this view, evaluated by the engine and, as the page of another
/// instance with a list of instances, by the directory.
async fn pages(view: &str) -> [Harness; 2] {
    let instances = "<ul>{s.cards.map((c) => <li>{c.card}</li>)}</ul>";
    let [engine, directory] =
        ["", instances].map(|instances| PAGE.replace("VIEW", view).replace("INSTANCES", instances));
    [
        Harness::install(compile(&engine), &[1, 2]).await,
        Made::of(&directory, &[]).await.app,
    ]
}

/// The addresses of the links that a page shows.
fn addresses(view: &View) -> Vec<&str> {
    view.all("a")
        .map(|link| link.attributes.get("href").map_or("", String::as_str))
        .collect()
}

async fn press(app: &mut Harness, button: &str) {
    let answer = app.fire(0, click(button)).await;
    assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
}

#[tokio::test]
async fn a_press_changes_a_row_with_a_link_at_once() {
    for mut app in pages(ENTRIES).await {
        press(&mut app, "Add").await;
        let submitted = app.submit(0, click("Finish"));
        for person in [0, 1] {
            assert_eq!(app.view(person).all("a").count(), 1);
        }
        assert_eq!(app.view(0).one("em").text, "done");
        app.settle(submitted).await;
        assert_eq!(app.view(0).one("em").text, "done");
        app.shutdown().await;
    }
}

/// Only the server knows whether a link to the new row opens.
#[tokio::test]
async fn a_new_row_shows_at_once_and_gets_its_link_with_the_answer() {
    for mut app in pages(ENTRIES).await {
        for links in [0, 1] {
            let submitted = app.submit(0, click("Add"));
            assert_eq!(texts(app.view(0), "p").len(), links + 1);
            assert_eq!(app.view(0).all("a").count(), links);
            app.settle(submitted).await;
            assert_eq!(app.view(0).all("a").count(), links + 1);
        }
        app.shutdown().await;
    }
}

/// Only the server has evidence that a person entered an address.
#[tokio::test]
async fn an_address_that_a_person_enters_is_a_link_after_the_answer() {
    for mut app in pages(ADDRESS).await {
        let address = "https://example.com/a";
        let submitted = app.submit(0, publish(address));
        assert_eq!(texts(app.view(0), "p"), [address]);
        assert_eq!(app.view(0).all("a").count(), 0);
        app.settle(submitted).await;
        let submitted = app.submit(0, click("More"));
        for person in [0, 1] {
            assert_eq!(addresses(app.view(person)), [address]);
        }
        app.settle(submitted).await;
        app.shutdown().await;
    }
}

/// A page of an earlier version does not decide where a link leads.
#[tokio::test]
async fn a_page_that_cannot_draw_links_gets_them_from_the_server() {
    for mut app in pages(ENTRIES).await {
        press(&mut app, "Add").await;
        let linked = addresses(app.view(0)).concat();
        app.reopen_with(&["base", "computed-views"]).await;
        assert_eq!(addresses(app.view(0)), [&linked]);
        let submitted = app.submit(0, click("Finish"));
        assert_eq!(app.view(0).all("em").count(), 0);
        app.settle(submitted).await;
        assert_eq!(app.view(0).one("em").text, "done");
        assert_eq!(addresses(app.view(0)), [&linked]);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn an_address_that_code_makes_shows_at_once_as_a_text() {
    for mut app in pages(ADDRESS).await {
        let submitted = app.submit(0, click("Make"));
        let shown = ["https://example.com/0"];
        assert_eq!(texts(app.view(0), "p"), shown);
        assert_eq!(app.view(0).all("a").count(), 0);
        app.settle(submitted).await;
        assert_eq!(texts(app.view(0), "p"), shown);
        assert_eq!(app.view(0).all("a").count(), 0);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_press_changes_the_title_at_once() {
    for mut app in pages("<b>{s.count}</b>").await {
        assert_eq!(app.view(0).title.as_deref(), Some("Page 0"));
        let submitted = app.submit(0, click("More"));
        assert_eq!(app.view(0).title.as_deref(), Some("Page 1"));
        assert_eq!(app.view(0).one("b").text, "1");
        app.settle(submitted).await;
        for person in [0, 1] {
            assert_eq!(app.view(person).title.as_deref(), Some("Page 1"));
        }
        app.shutdown().await;
    }
}

/// A page of an earlier version takes its title only from a finished view.
#[tokio::test]
async fn a_page_that_cannot_draw_links_gets_its_title_from_the_server() {
    for known in [&["base"][..], &["base", "computed-views"]] {
        for mut app in pages("<b>{s.count}</b>").await {
            app.reopen_with(known).await;
            let submitted = app.submit(0, click("More"));
            assert_eq!(app.view(0).title.as_deref(), Some("Page 0"));
            app.settle(submitted).await;
            assert_eq!(app.view(0).title.as_deref(), Some("Page 1"));
            app.shutdown().await;
        }
    }
}
