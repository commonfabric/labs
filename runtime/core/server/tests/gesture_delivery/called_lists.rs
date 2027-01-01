//! What the verbs of other instances read and leave in the tab of the person who
//! pressed a button (CLIENT-53, CLIENT-54).

use super::*;

/// The note and the poll each have lines in the tab. `TAKE` is the body of a verb
/// that both offer, and `SEND` the one of the page's handler, which gets the
/// `item` beside the button. `SAVE` is what a button of theirs changes in the tab.
const PAGE: &str = r#"
import { type Default, handler, type InstanceRef, type Members, pattern, type PatternState, type PerSession, UI, type Verb } from "@commonfabric/pattern-language";
interface Line { text: string }
interface Pin {
  sent: Default<number, 0>;
  mark: PerSession<Default<string, "none">>;
  lines: PerSession<Default<Line[], []>>;
}
interface Card { title: string; take: Verb<void> }
const write = handler<void, Pin>((_, s) => { s.lines.push({ text: "draft" }); });
const take = handler<void, Pin>((_, s) => { TAKE });
const save = handler<void, Pin>((_, s) => { s.sent = 10; SAVE });
export const Note = pattern((s: PatternState<Pin>) => ({
  title: "Note", take: take(s),
  [UI]: <div><b>{s.sent}</b><i>{s.lines.length}</i><code>{s.mark}</code><button onClick={write(s)}>Write</button><button onClick={save(s)}>Save</button></div>,
}));
export const Poll = pattern((s: PatternState<Pin>) => ({
  title: "Poll", take: take(s),
  [UI]: <div><b>{s.sent}</b><i>{s.lines.length}</i><code>{s.mark}</code><button onClick={write(s)}>Write</button><button onClick={save(s)}>Save</button></div>,
}));
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({ [UI]: <div>{s.item}</div> }));
export const Gallery = pattern((_: PatternState<{}>) => {
  const note = Note({});
  const poll = Poll({});
  return { [UI]: <div><Adapter item={note} /><Adapter item={poll} /></div> };
});
interface Reader {
  items: Members<Card>;
  cards: Default<{ name: string }[], []>;
  mine: PerSession<Default<Line[], []>>;
}
const send = handler<{ item: InstanceRef<Card> }, Reader>(({ item }, s) => { SEND });
export default pattern((s: PatternState<Reader>) => {
  const sent = send(s);
  return { [UI]: <main>
    {s.items.map((item) => <div>{item}<button onClick={() => sent({ item })}>{item.title}</button></div>)}
    <em>{s.mine.length}</em>
  </main> };
});"#;

/// Counts the lines and removes them.
const EMPTY: &str =
    "s.sent = s.sent + s.lines.length; for (const line of s.lines) s.lines.remove(line);";

/// Two tabs of a person and one of another. The first engine serves the page.
/// `instance_bindings` has the same for the directory.
async fn page(take: &str, send: &str) -> Harness {
    page_with(take, send, "").await
}

async fn page_with(take: &str, send: &str, save: &str) -> Harness {
    let page = PAGE.replace("TAKE", take).replace("SEND", send);
    let page = page.replace("SAVE", save);
    let mut app = Harness::members(compile(&page), &[1, 2, 1], None).await;
    app.open_parts().await;
    app
}

#[track_caller]
fn committed(answer: &Delivery) {
    let outcome = &answer.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{outcome:?}"
    );
}

/// What a tab shows of the note and the poll: what they stored, how many lines
/// they have in the tab, and their mark.
fn shown(app: &Harness, tab: usize) -> [[String; 3]; 2] {
    let [sent, lines, marks] = ["b", "i", "code"].map(|tag| texts(app.view(tab), tag));
    [0, 1].map(|n| [&sent, &lines, &marks].map(|all| all[n].clone()))
}

/// Adds a line to the note or the poll.
async fn write(app: &mut Harness, tab: usize, member: usize) {
    app.fire(tab, click("Write").nth(member)).await;
}

/// The page's button empties the unsent list of an instance that the page
/// embeds, in this tab and in no other.
#[tokio::test]
async fn a_button_of_the_page_empties_a_list_of_the_member() {
    let mut app = page(EMPTY, "item.take();").await;
    for (tab, member) in [(0, 0), (0, 0), (0, 1), (2, 0)] {
        write(&mut app, tab, member).await;
    }
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0), [["2", "0", "none"], ["0", "1", "none"]]);
    assert_eq!(shown(&app, 2), [["2", "1", "none"], ["0", "0", "none"]]);
    assert_eq!(shown(&app, 1), [["2", "0", "none"], ["0", "0", "none"]]);

    // The server keeps no line that the tab no longer has.
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["2", "0", "none"]);
    committed(&app.fire(2, click("Note")).await);
    assert_eq!(shown(&app, 2)[0], ["3", "0", "none"]);
    app.shutdown().await;
}

/// A later call of an event reads what an earlier one left, and the tab gets the
/// rows that the calls added.
#[tokio::test]
async fn each_call_of_an_event_reads_what_the_last_one_left() {
    let take = "s.sent = s.sent * 10 + s.lines.length; \
                for (const line of s.lines) s.lines.remove(line); \
                s.lines.push({ text: \"again\" }); s.mark = s.mark + \"+\";";
    let send = "item.take(); s.mine.push({ text: \"sent\" }); item.take();";
    let mut app = page(take, send).await;
    for member in [0, 0, 0, 1] {
        write(&mut app, 0, member).await;
    }
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0), [["31", "1", "none++"], ["0", "1", "none"]]);
    assert_eq!(app.view(0).one("em").text, "1");
    assert_eq!(shown(&app, 2), [["31", "0", "none"], ["0", "0", "none"]]);
    assert_eq!(app.view(2).one("em").text, "0");

    // The next event carries the rows that the calls added.
    write(&mut app, 0, 0).await;
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["3121", "1", "none++++"]);
    app.shutdown().await;
}

/// The page continues on another session with the lines that the calls left.
#[tokio::test]
async fn a_called_list_survives_a_new_connection() {
    let take = "s.sent = s.sent * 10 + s.lines.length; s.lines.push({ text: \"again\" });";
    let mut app = page(take, "item.take();").await;
    write(&mut app, 0, 0).await;
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["1", "2", "none"]);
    app.reconnect(0).await;
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["12", "3", "none"]);
    app.shutdown().await;
}

/// An earlier browser states no list of a called instance. A verb that reads one
/// is refused, and does not take the list for empty.
#[tokio::test]
async fn an_earlier_browser_cannot_lose_a_list_of_the_member() {
    let mut app = page(EMPTY, "item.take();").await;
    app.reconnect_earlier(0).await;
    write(&mut app, 0, 0).await;
    let refused = app.fire(0, click("Note")).await.outcome;
    assert!(
        matches!(&refused, Some(Outcome::Refused { reason } | Outcome::Rejected { reason })
            if reason.class() == ReasonClass::Unavailable),
        "{refused:?}"
    );
    assert_eq!(shown(&app, 0)[0], ["0", "1", "none"]);
    app.reconnect(0).await;
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["1", "0", "none"]);
    app.shutdown().await;
}

/// An earlier browser keeps its own lines if a verb adds one, as if it had not
/// called the verb. A verb that reads none of them commits (CLIENT-54).
#[tokio::test]
async fn an_earlier_browser_can_call_a_verb_that_only_adds_a_line() {
    let take = "s.sent = s.sent + 1; s.lines.push({ text: \"added\" });";
    let mut app = page(take, "item.take();").await;
    app.reconnect_earlier(0).await;
    write(&mut app, 0, 0).await;
    for sent in ["1", "2"] {
        committed(&app.fire(0, click("Note")).await);
        assert_eq!(shown(&app, 0)[0], [sent, "1", "none"]);
    }
    app.shutdown().await;
}

/// A press at once after another one waits if the first called a verb that can
/// change what the second one's verb reads. The browser has the new lines only with
/// the answer (CLIENT-53).
#[tokio::test]
async fn a_press_waits_for_the_answer_to_a_call_that_changes_what_it_reads() {
    let mut app = page(EMPTY, "item.take();").await;
    write(&mut app, 0, 0).await;
    let first = app.submit(0, click("Note"));
    // The poll has its own lines, and the note's own button reads none.
    let other = app.submit(0, click("Poll"));
    assert!(!other.waits_for(&first));
    let again = app.submit(0, click("Note"));
    assert!(again.waits_for(&first));
    let line = app.submit(0, click("Write").nth(0));
    assert!(!line.waits_for(&first));
    committed(&app.settle(first).await);
    committed(&app.settle(other).await);
    // The line that the tab got since then is not in the call.
    committed(&app.settle(again).await);
    assert_eq!(shown(&app, 0)[0], ["1", "1", "none"]);
    committed(&app.fire(0, click("Note")).await);
    assert_eq!(shown(&app, 0)[0], ["2", "0", "none"]);
    app.shutdown().await;
}

/// CLIENT-44: a press can take along values that a button of the member has just
/// changed. It then depends on that press, also if only the rows of a list differ.
#[tokio::test]
async fn a_press_depends_on_a_press_of_the_member_that_it_calls() {
    let take = "s.sent = s.sent + s.lines.length + (s.mark === \"saved\" ? 5 : 0);";
    let empty = "for (const line of s.lines) s.lines.remove(line);";
    for (save, stored) in [("s.mark = \"saved\";", "16"), (empty, "10")] {
        let mut app = page_with(take, "item.take();", save).await;
        write(&mut app, 0, 0).await;
        let first = app.submit(0, click("Save").nth(0));
        let second = app.submit(0, click("Note"));
        let sent = |press: &gesture::Submission| press.event.clone().unwrap();
        assert_eq!(
            sent(&second).dependencies,
            [sent(&first).client_event_id],
            "{save}"
        );
        committed(&app.settle(first).await);
        committed(&app.settle(second).await);
        assert_eq!(shown(&app, 0)[0][0], stored, "{save}");
        app.shutdown().await;
    }
}

/// The verb writes only what everyone shares, so the next press does not wait.
#[tokio::test]
async fn a_press_does_not_wait_for_a_call_that_changes_nothing_in_the_tab() {
    let mut app = page("s.sent = s.sent + s.lines.length + 1;", "item.take();").await;
    write(&mut app, 0, 0).await;
    let first = app.submit(0, click("Note"));
    let second = app.submit(0, click("Note"));
    assert!(second.event.is_some());
    committed(&app.settle(first).await);
    committed(&app.settle(second).await);
    assert_eq!(shown(&app, 0)[0], ["4", "1", "none"]);
    app.shutdown().await;
}
