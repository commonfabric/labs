//! Parts of a page that a tab hides and shows with a field of its own, where
//! the server computes what they contain.

use super::*;

const PAGE: &str = r#"
import {
  type Confidential, type CurrentPrincipal, type Default, handler, pattern,
  type PatternState, type PerSession, type PerSpace, type PerUser, UI,
} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>;
interface State {
  shown: PerSession<Default<boolean, false>>;
  more: PerSession<Default<boolean, false>>;
  open: PerUser<Private<Default<boolean, true>>>;
  draft: PerUser<Private<Default<string, "">>>;
  notes: PerSpace<Default<string[], []>>;
}
type Typed = { detail: { value: string } };
const keep = handler<Typed, Pick<State, "draft">>(({ detail }, s) => { s.draft = detail.value; });
const flip = handler<void, State>((_, s) => { s.shown = !s.shown; });
const extend = handler<void, State>((_, s) => { s.more = !s.more; });
const close = handler<void, State>((_, s) => { s.open = !s.open; });
const add = handler<{ note: string }, State>(({ note }, s) => { s.notes = [...s.notes, note]; });
const Reply = pattern((s: PatternState<Pick<State, "draft">>) => ({
  [UI]: <cf-textarea value={s.draft} oncf-input={keep(s)} />
}));
export default pattern((s: PatternState<State>) => { const put = add(s); return { [UI]: <main>
  <button onClick={flip(s)}>Flip</button>
  <button onClick={extend(s)}>More</button>
  <button onClick={close(s)}>Close</button>
  <button onClick={() => put({ note: "Fig" })}>Add</button>
  <ul>{s.notes.map((note) => <li>{note}</li>)}</ul>
  BODY
</main> }; });"#;

const EDITOR: &str = "<cf-textarea value={s.draft} oncf-input={keep(s)} />";

async fn open(body: &str) -> Harness {
    let source = PAGE.replace("BODY", body);
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), &source, &compiled);
    Harness::start(dir, compiled, &[1]).await
}

async fn commit(app: &mut Harness, gesture: Gesture<'_>) {
    let answer = app.fire(0, gesture).await;
    assert!(
        matches!(answer.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        answer.outcome
    );
}

fn values(view: &View) -> Vec<String> {
    view.all("cf-textarea").map(|e| e.value.clone()).collect()
}

/// The server withholds a private text from a part that it does not show. The
/// page therefore has no text to put into the editor before the reply.
#[tokio::test]
async fn an_editor_that_a_tab_shows_again_never_draws_an_empty_text() {
    for body in [
        format!("{{s.shown && <div>{EDITOR}</div>}}"),
        format!("{{s.shown ? {EDITOR} : <i>closed</i>}}"),
        format!("{{s.shown && <div><h2>Draft</h2>{{s.draft !== undefined && {EDITOR}}}</div>}}"),
    ] {
        let mut app = open(&body).await;
        app.fire(0, click("Flip")).await;
        commit(
            &mut app,
            on("cf-textarea", "cf-input", json!({"value":"Milk"})),
        )
        .await;
        for _ in 0..2 {
            let hidden = app.submit(0, click("Flip"));
            assert!(values(&hidden.predicted).is_empty(), "{body}");
            app.settle(hidden).await;
            let shown = app.submit(0, click("Flip"));
            assert!(values(&shown.predicted).is_empty(), "{body}");
            app.settle(shown).await;
            assert_eq!(values(app.view(0)), ["Milk"], "{body}");
        }

        // The page still has the text if the server did not yet reply.
        let hidden = app.submit(0, click("Flip"));
        assert!(values(&hidden.predicted).is_empty(), "{body}");
        let shown = app.submit(0, click("Flip"));
        assert_eq!(values(&shown.predicted), ["Milk"], "{body}");
        app.settle(hidden).await;
        app.settle(shown).await;
        assert_eq!(values(app.view(0)), ["Milk"], "{body}");
        app.shutdown().await;
    }
}

/// A count is no secret, but the server computes it only for the part that it
/// shows.
#[tokio::test]
async fn a_part_that_a_tab_shows_never_draws_a_blank_count_or_argument() {
    let count = "{s.shown && <b>{`${s.notes.length} notes`}</b>}";
    let argument = "{s.shown && <button onClick={() => put({ note: `${s.notes.length} more` })}>Copy</button>}";
    let mut app = open(&format!("<p>{count}{argument}</p>")).await;
    commit(&mut app, click("Add")).await;
    let shown = app.submit(0, click("Flip"));
    assert_eq!(texts(&shown.predicted, "b"), [] as [&str; 0]);
    assert!(
        texts(&shown.predicted, "button")
            .iter()
            .all(|b| b != "Copy")
    );
    app.settle(shown).await;
    assert_eq!(texts(app.view(0), "b"), ["1 notes"]);
    commit(&mut app, click("Copy")).await;
    assert_eq!(texts(app.view(0), "li"), ["Fig", "1 more"]);
    app.shutdown().await;
}

/// Each part waits only for what it needs itself.
#[tokio::test]
async fn a_part_that_needs_nothing_from_the_server_shows_at_once() {
    let body = format!(
        "<div>{{s.shown && <h2>Tips</h2>}}{{s.shown && <h3>Reply {{s.more && {EDITOR}}}</h3>}}</div>"
    );
    let mut app = open(&body).await;
    commit(&mut app, click("Add")).await;
    let shown = app.submit(0, click("Flip"));
    assert_eq!(texts(&shown.predicted, "h2"), ["Tips"]);
    app.settle(shown).await;
    assert_eq!(app.view(0).all("h3").count(), 1);
    assert!(values(app.view(0)).is_empty());
    app.fire(0, click("More")).await;
    assert_eq!(values(app.view(0)), [""]);
    app.shutdown().await;
}

/// The page passes its field to the first pattern. The second one has a field of
/// its own.
#[tokio::test]
async fn an_editor_in_a_nested_pattern_shows_the_private_text_of_its_field() {
    for reply in ["<Reply draft={s.draft} />", "<Reply />"] {
        let body = format!("{{s.open && <aside>{reply}</aside>}}");
        let mut app = open(&body).await;
        commit(
            &mut app,
            on("cf-textarea", "cf-input", json!({"value":"Milk"})),
        )
        .await;
        assert_eq!(values(app.view(0)), ["Milk"], "{reply}");
        commit(&mut app, click("Close")).await;
        assert!(values(app.view(0)).is_empty(), "{reply}");
        let shown = app.submit(0, click("Close"));
        assert!(values(&shown.predicted).is_empty(), "{reply}");
        app.settle(shown).await;
        assert_eq!(values(app.view(0)), ["Milk"], "{reply}");
        app.reload(0).await;
        assert_eq!(values(app.view(0)), ["Milk"], "{reply}");
        app.shutdown().await;
    }
}

/// The server draws the nested pattern. It sends the text that the page passes
/// to it only in the pattern's own window.
#[tokio::test]
async fn an_editor_in_a_nested_pattern_that_a_tab_shows_again_never_draws_an_empty_text() {
    for reply in ["<Reply draft={s.draft} />", "<Reply />"] {
        let body = format!("{{s.shown && <aside>{reply}</aside>}}");
        let mut app = open(&body).await;
        app.fire(0, click("Flip")).await;
        commit(
            &mut app,
            on("cf-textarea", "cf-input", json!({"value":"Milk"})),
        )
        .await;
        for _ in 0..2 {
            let hidden = app.submit(0, click("Flip"));
            assert!(values(&hidden.predicted).is_empty(), "{reply}");
            app.settle(hidden).await;
            let shown = app.submit(0, click("Flip"));
            let predicted = values(&shown.predicted);
            assert!(
                predicted.iter().all(|text| text == "Milk"),
                "{reply} {predicted:?}"
            );
            app.settle(shown).await;
            assert_eq!(values(app.view(0)), ["Milk"], "{reply}");
        }
        app.shutdown().await;
    }
}
