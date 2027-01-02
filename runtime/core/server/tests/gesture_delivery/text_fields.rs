//! Pages with a text control in the same view as what a press changes.

use super::*;

const PAGE: &str = r#"
import {
  type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, handler,
  listWithSkip, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface State {
  title: Default<string, "">;
  entries: Default<{ text: string }[], []>;
  notes: AllowListingSkip<Confidential<Default<{ text: string }[], []>, Own>>;
}
const rename = handler<{ value: string }, State>(({ value }, s) => { s.title = value; });
const enter = handler<void, State>((_, s) => { s.entries.push({ text: s.title }); });
const write = handler<{ text: string }, State>(({ text }, s) => { s.notes.push({ text }); });
export default pattern((s: PatternState<State>) => {
  const add = write(s);
  return { [UI]: <main>
    <cf-input value={s.title} oncf-input={rename(s)} /><b>{s.entries.length}</b>
    <button onClick={enter(s)}>Enter</button>
    <button onClick={() => add({ text: "milk" })}>Write</button>
    {listWithSkip(s.notes).map((note) => <p><cf-textarea value={note.text} />{note.text}</p>)}
  </main> };
});"#;

#[tokio::test]
async fn what_is_beside_a_text_control_changes_before_the_answer() {
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    let enter = app.submit(0, click("Enter"));
    assert_eq!(enter.predicted.one("b").text, "1");
    app.settle(enter).await;
    let text = on("cf-input", "cf-input", json!({ "value": "Tea" }));
    let rename = app.submit(0, text);
    assert_eq!(rename.predicted.one("cf-input").value, "Tea");
    app.settle(rename).await;
    for person in [0, 1] {
        assert_eq!(app.view(person).one("b").text, "1");
        assert_eq!(app.view(person).one("cf-input").value, "Tea");
    }
    app.shutdown().await;
}

/// The cover makes the server draw the view, which also shows the draft. The
/// handler reads a stored value before it keeps the draft.
#[tokio::test]
async fn a_draft_stays_in_its_control_of_a_view_that_the_server_draws() {
    const PAGE: &str = r#"
import {
  type BlobRef, type Confidential, type CurrentPrincipal, type Default, handler, pattern,
  type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}];
interface State {
  open: Default<boolean, true>;
  cover?: BlobRef;
  draft: PerSession<Confidential<Default<string, "">, Own>>;
}
const edit = handler<{ value: string }, State>(({ value }, s) => {
  if (!s.open) throw new Error("closed");
  s.draft = value;
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  {s.cover !== undefined && <img src={s.cover} alt="" />}
  <cf-input value={s.draft} oncf-input={edit(s)} /><b>{s.draft}</b>
</main> }));"#;
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    for draft in ["Tea", "Tea and", ""] {
        let edit = on("cf-input", "cf-input", json!({ "value": draft }));
        let edit = app.submit(0, edit);
        assert_eq!(edit.predicted.one("cf-input").value, draft);
        assert_eq!(edit.predicted.one("b").text, draft);
        app.settle(edit).await;
        assert_eq!(app.view(0).one("cf-input").value, draft);
        assert_eq!(app.view(0).one("b").text, draft);
    }
    app.shutdown().await;
}

/// A component that does not save the text to a field of this person shows
/// nothing, also on the page of the person who may read it.
#[tokio::test]
async fn a_control_that_may_not_have_a_private_text_stays_blank() {
    let mut app = Harness::everyone_writes(compile(PAGE), &[1, 2]).await;
    let write = app.submit(0, click("Write"));
    assert_eq!(texts(&write.predicted, "p"), ["milk"]);
    assert_eq!(write.predicted.one("cf-textarea").value, "");
    app.settle(write).await;
    for _ in 0..2 {
        assert_eq!(texts(app.view(0), "p"), ["milk"]);
        assert_eq!(app.view(0).one("cf-textarea").value, "");
        assert!(texts(app.view(1), "p").is_empty());
        app.reload(0).await;
    }
    app.shutdown().await;
}
