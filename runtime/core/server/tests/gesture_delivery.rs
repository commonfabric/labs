//! Gesture delivery from compiled TSX through mounted row-client listeners.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

#[path = "support/bundle.rs"]
mod bundle;
#[path = "support/gesture.rs"]
mod gesture;
#[path = "gesture_delivery/new_rows.rs"]
mod new_rows;

use commonfabric_core_abi::event_arguments;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::{Reference, Value};
use commonfabric_core_ir::plan::{RuleTrigger, decode_executable};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::protocol::{Outcome, Reason, ReasonClass};
use commonfabric_core_store::members::Role;
use gesture::*;
use serde_json::json;

const COUNTER: &str = r#"
import { handler, pattern, UI, type PatternState, type PerSpace, type Default } from "@commonfabric/pattern-language";
interface State { count: PerSpace<Default<number, 0>> }
const increment = handler<void, State>((_, s) => { s.count = s.count + 1; });
export const Counter = pattern((s: PatternState<State>) => {
  const bump = increment(s);
  return { bump, [UI]: <div>
    <span>{s.count}</span>
    <button type="button" onClick={bump}>Bump</button>
  </div> };
});
"#;

async fn check_counter(source: &str, public: bool) {
    let compiled = compile(source);
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    assert_eq!(plan.interface.verbs.len(), usize::from(public));
    assert_eq!(
        plan.handlers
            .values()
            .next()
            .unwrap()
            .exported_verb
            .is_some(),
        public
    );
    let mut app = Harness::install(compiled, &[1, 2]).await;
    assert_eq!(app.view(0).one("button").attributes["type"], "button");
    assert_eq!(app.view(0).one("span").text, "0");
    let result = app.fire(0, click("Bump")).await;
    let live = [
        app.view(0).one("span").text.clone(),
        app.view(1).one("span").text.clone(),
    ];
    app.reload(0).await;
    let reloaded = app.view(0).one("span").text.clone();
    app.shutdown().await;
    assert!(
        result.submission.event.is_some(),
        "Rendered Bump click emitted no server event (client refused = {})",
        result.submission.predicted.refused
    );
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    assert_eq!(result.submission.predicted.one("span").text, "1");
    assert_eq!(result.broadcasts, 1);
    assert_eq!(live, ["1", "1"]);
    assert_eq!(reloaded, "1");
}

#[tokio::test]
async fn exported_click_commits_broadcasts_and_survives_reload() {
    check_counter(COUNTER, true).await;
}

#[tokio::test]
async fn a_counter_predicts_clicks_alongside_a_sorted_list() {
    let source = COUNTER
        .replace(
            "interface State {",
            "interface State { items: PerSpace<Default<{rank: number}[], []>>;",
        )
        .replace(
            "<span>",
            "{s.items.toSorted((a,b) => b.rank-a.rank).slice(0,3).map(i => <p>{i.rank}</p>)}<span>",
        );
    check_counter(&source, true).await;
}

/// Bob adds a note while Alice closes the list, so his page still shows it as
/// open. A page does not predict a row of a shared list. It gets the rows of the
/// branch that the server runs.
#[tokio::test]
async fn a_page_shows_only_the_rows_of_the_branch_that_the_server_ran() {
    let source = r#"
import { handler, pattern, UI, type PatternState, type PerSpace, type Default } from "@commonfabric/pattern-language";
interface State {
  open: PerSpace<Default<boolean, true>>;
  notes: PerSpace<Default<{ text: string }[], []>>;
}
const close = handler<void, State>((_, s) => { s.open = false; });
const add = handler<void, State>((_, s) => {
  if (s.open) {
    s.notes.push({ text: "first" });
    s.notes.push({ text: "second" });
  } else {
    s.notes.push({ text: "late" });
  }
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <em>{s.open ? "open" : "closed"}</em>
    <button onClick={add(s)}>Add</button>
    <button onClick={close(s)}>Close</button>
    {s.notes.map((note) => <p>{note.text}</p>)}
  </main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.submit(1, click("Add"));
    assert_eq!(added.predicted.one("em").text, "open");
    assert!(texts(&added.predicted, "p").is_empty());
    app.fire(0, click("Close")).await;
    assert_eq!(app.view(1).one("em").text, "closed");
    let added = app.settle(added).await;
    assert!(
        matches!(added.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        added.outcome
    );
    for viewer in 0..2 {
        assert_eq!(texts(app.view(viewer), "p"), ["late"]);
        app.reload(viewer).await;
        assert_eq!(texts(app.view(viewer), "p"), ["late"]);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_session_condition_hides_a_child_that_the_server_composes() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI,
} from "@commonfabric/pattern-language";
interface State {
  days: PerSpace<Default<{ day: number }[], []>>;
  shown: PerSession<Default<boolean, true>>;
}
const plan = handler<void, State>((_, s) => { s.days.push({ day: 3 }); });
const toggle = handler<void, State>((_, s) => { s.shown = !s.shown; });
const Day = pattern((s: PatternState<{ day: number }>) => ({
  [UI]: <p>{s.day}<a href="https://example.com/">Help</a></p>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={plan(s)}>Plan</button>
    <button onClick={toggle(s)}>Toggle</button>
    {s.shown ? <Day day={1} /> : null}
    {s.days.map((d) => <section>{s.shown ? <Day day={d.day} /> : null}</section>)}
  </main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    app.fire(0, click("Plan")).await;
    let days = ["1Help", "3Help"];
    let paragraphs = |app: &Harness, viewer| {
        let elements = app.view(viewer).all("p");
        elements.map(|e| e.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(paragraphs(&app, 0), days);
    let hide = app.submit(0, click("Toggle"));
    assert!(paragraphs(&app, 0).is_empty());
    app.settle(hide).await;
    assert!(paragraphs(&app, 0).is_empty());
    assert_eq!(paragraphs(&app, 1), days);
    app.fire(0, click("Toggle")).await;
    assert_eq!(paragraphs(&app, 0), days);
    // Both edits can be waiting when the server answers the first one.
    let hide = app.submit(0, click("Toggle"));
    let show = app.submit(0, click("Toggle"));
    app.settle(hide).await;
    app.settle(show).await;
    for viewer in 0..2 {
        assert_eq!(paragraphs(&app, viewer), days);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn an_array_input_renders_alongside_a_sorted_list() {
    let source = r#"
import { handler, pattern, UI, type Default, type PatternState, type PerSpace } from "@commonfabric/pattern-language";
interface State {
  items: PerSpace<Default<{rank: number}[], []>>;
  labels: PerSpace<Default<string[], []>>;
}
const add = handler<void, State>((_, s) => {
  s.labels = ["Fig", "Pear"];
  s.items.push({rank: 2});
});
export const Board = pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button>
    {s.items.toSorted((a,b) => b.rank-a.rank).slice(0,1).map(i => <p>{i.rank}</p>)}
    {s.labels.map(label => <span>{label}</span>)}
  </main>
}));"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    assert_eq!(app.view(0).all("span").count(), 0);
    let result = app.fire(0, click("Add")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    let check = |view: &View| {
        assert_eq!(view.one("p").text, "2");
        let labels: Vec<_> = view.all("span").map(|e| e.text.as_str()).collect();
        assert_eq!(labels, ["Fig", "Pear"]);
    };
    check(app.view(0));
    app.reload(0).await;
    check(app.view(0));
    app.shutdown().await;
}

/// A page shows the elements of a list that a check found present. The list
/// comes and goes while the page is open.
#[tokio::test]
async fn an_optional_list_renders_while_it_is_present() {
    let source = r#"
import { handler, pattern, UI, type PatternState, type PerSpace } from "@commonfabric/pattern-language";
interface State { labels?: PerSpace<string[]> }
const fill = handler<void, State>((_, s) => { s.labels = ["Fig", "Pear"]; });
const clear = handler<void, State>((_, s) => { s.labels = undefined; });
export const Board = pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={fill(s)}>Fill</button>
    <button onClick={clear(s)}>Clear</button>
    {s.labels ? <ul>{s.labels.map(label => <li>{label}</li>)}</ul> : <p>none</p>}
  </main>
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let shows = |app: &Harness, labels: &[&str]| {
        for viewer in 0..2 {
            assert_eq!(texts(app.view(viewer), "li"), labels, "viewer {viewer}");
            let none = app.view(viewer).all("p").count();
            assert_eq!(none, usize::from(labels.is_empty()), "viewer {viewer}");
        }
    };
    shows(&app, &[]);
    for (button, labels) in [
        ("Fill", &["Fig", "Pear"][..]),
        ("Clear", &[]),
        ("Fill", &["Fig", "Pear"]),
    ] {
        let result = app.fire(0, click(button)).await;
        assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
        shows(&app, labels);
        app.reload(1).await;
        shows(&app, labels);
    }
    app.shutdown().await;
}

fn texts(view: &View, tag: &str) -> Vec<String> {
    view.all(tag).map(|e| e.text.clone()).collect()
}

const WEEK: &str = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSpace, UI,
} from "@commonfabric/pattern-language";
interface Hour { part: string; from: number }
interface State {
  hours: PerSpace<Default<Hour[], []>>;
  days: PerSpace<Default<{ day: number }[], []>>;
}
const add = handler<void, State>((_, s) => {
  s.hours.push({ part: s.hours.length === 0 ? "a" : "b", from: 7 });
});
const clear = handler<void, State>((_, s) => {
  for (const hour of s.hours) s.hours.remove(hour);
});
const plan = handler<void, State>((_, s) => {
  for (const day of [3, 4]) s.days.push({ day });
});
const Day = pattern((s: PatternState<{ day: number; hours: Hour[] }>) => ({
  [UI]: <p>{s.day}:{s.hours.map((h) => <b>{h.part}</b>)}</p>,
}));
PATTERNS
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button>
    <button onClick={clear(s)}>Clear</button>
    <button onClick={plan(s)}>Plan</button>
    <em>{s.hours.length}</em>
    SITE
  </main>,
}));"#;

/// Returns the week with `site` in its page and `patterns` beside `Day`.
fn week(patterns: &str, site: &str) -> String {
    WEEK.replace("PATTERNS", patterns).replace("SITE", site)
}

/// Checks each paragraph for every viewer as the shared list grows and empties.
async fn check_passed_list(source: &str, days: &[&str]) {
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let shows = |app: &Harness, parts: &str| {
        let expected: Vec<_> = days.iter().map(|day| format!("{day}:{parts}")).collect();
        for viewer in 0..2 {
            assert_eq!(texts(app.view(viewer), "p"), expected, "viewer {viewer}");
        }
    };
    app.fire(0, click("Plan")).await;
    shows(&app, "");
    for (actor, button, parts) in [(0, "Add", "a"), (1, "Add", "ab"), (0, "Clear", "")] {
        let result = app.fire(actor, click(button)).await;
        assert!(
            matches!(result.outcome, Some(Outcome::Committed { .. })),
            "{button}: {:?}",
            result.outcome
        );
        shows(&app, parts);
        app.reload(1).await;
        shows(&app, parts);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_renders_a_stored_list_from_its_parent() {
    check_passed_list(&week("", "<Day day={3} hours={s.hours} />"), &["3"]).await;
}

#[tokio::test]
async fn each_mapped_child_renders_the_same_stored_list() {
    let site = "{s.days.map((d) => <Day day={d.day} hours={s.hours} />)}";
    check_passed_list(&week("", site), &["3", "4"]).await;
}

#[tokio::test]
async fn a_child_forwards_a_stored_list_to_its_own_child() {
    let nested = r#"
const Nested = pattern((s: PatternState<{ hours: Hour[] }>) => ({
  [UI]: <i><Day day={5} hours={s.hours} /></i>,
}));"#;
    check_passed_list(&week(nested, "<Nested hours={s.hours} />"), &["5"]).await;
}

#[tokio::test]
async fn a_child_renders_a_plain_array_beside_a_stored_list() {
    let tags = r#"
interface Tagged { tags: PerSpace<Default<string[], []>> }
const tag = handler<void, Tagged>((_, s) => { s.tags = ["x", "y"]; });
const Tags = pattern((s: PatternState<{ tags: string[] }>) => ({
  [UI]: <ul>{s.tags.map((tag) => <li>{tag}</li>)}</ul>,
}));"#;
    let site = r#"<button onClick={tag(s)}>Tag</button>
    <Day day={3} hours={s.hours} />
    <Tags tags={s.tags} />"#;
    let source = week(tags, site).replace("PatternState<State>", "PatternState<State & Tagged>");
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    for button in ["Add", "Tag"] {
        let result = app.fire(0, click(button)).await;
        assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    }
    for viewer in 0..2 {
        assert_eq!(texts(app.view(viewer), "p"), ["3:a"]);
        assert_eq!(texts(app.view(viewer), "li"), ["x", "y"]);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_with_its_own_field_works_while_a_child_with_a_list_is_hidden() {
    let counter = r#"
interface Counter { label: string; count: PerSession<Default<number, 0>> }
const bump = handler<void, Pick<Counter, "count">>((_, s) => { s.count += 1; });
const Card = pattern((s: PatternState<Counter>) => ({
  [UI]: <i><span>{s.label}:{s.count}</span><button onClick={bump(s)}>Bump</button></i>,
}));"#;
    let site = r#"{s.days.length > 0 && <Day day={3} hours={s.hours} />}<Card label="x" />"#;
    let source = week(counter, site).replace("type PerSpace,", "type PerSession, type PerSpace,");
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, click("Add")).await;
    app.fire(0, click("Bump")).await;
    assert_eq!(app.view(0).one("span").text, "x:1");
    assert_eq!(app.view(1).one("span").text, "x:0");
    app.shutdown().await;
}

/// A part whose button sends the name that the part itself looks up.
const SIGN: &str = r#"
import {
  type Default, handler, pattern, type PatternState, UI, type Verb, type Wish,
} from "@commonfabric/pattern-language";
type State = { notes: Default<{ text: string }[], []> };
const sign = handler<{ name: string }, State>(({ name }, s) => {
  s.notes.push({ text: name });
});
const Sign = pattern((
  s: PatternState<{
    sign: Verb<{ name: string }>;
    name?: Wish<string, "home", "title">;
  }>,
) => ({
  [UI]: (
    <button type="button" onClick={() => s.sign({ name: s.name ?? "nobody" })}>
      Sign
    </button>
  ),
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main><Sign sign={sign(s)} />{s.notes.map((n) => <p>{n.text}</p>)}</main>,
}));"#;

const HOME: &str = r#"
import { pattern, type PatternState } from "@commonfabric/pattern-language";
export default pattern((_s: PatternState<{}>) => ({ title: "Ada" }));"#;

#[tokio::test]
async fn a_button_in_a_part_sends_the_name_that_the_part_looks_up() {
    let (page, home) = (compile(SIGN), compile(HOME));
    let dir = Harness::seed(&page, &[1, 2]);
    let home = commonfabric_core_ir::plan::decode_executable(&home.plan_bytes).unwrap();
    installed::root(dir.path(), 1, &socket::key(1), &home);
    // The second viewer has no home.
    let mut app = Harness::start(dir, page, &[1, 2]).await;
    for viewer in 0..2 {
        let result = app.fire(viewer, click("Sign")).await;
        assert!(
            matches!(result.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            result.outcome
        );
    }
    for viewer in 0..2 {
        assert_eq!(texts(app.view(viewer), "p"), ["Ada", "nobody"]);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_reads_the_rows_that_a_stored_list_names() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSpace, UI,
} from "@commonfabric/pattern-language";
interface Person { name: string }
interface Hour { part: string; person: Person }
interface State {
  people: PerSpace<Default<Person[], []>>;
  hours: PerSpace<Default<Hour[], []>>;
}
const add = handler<void, State>((_, s) => {
  s.people.push({ name: "Ada" });
  const person = s.people.find((p) => p.name === "Ada");
  if (person !== undefined) s.hours.push({ part: "a", person });
});
const Day = pattern((s: PatternState<{ hours: Hour[] }>) => ({
  [UI]: <p>{s.hours.map((h) => <b>{h.part}:{h.person.name}</b>)}</p>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main><button onClick={add(s)}>Add</button><Day hours={s.hours} /></main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let result = app.fire(0, click("Add")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    for viewer in 0..2 {
        assert_eq!(texts(app.view(viewer), "p"), ["a:Ada"]);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn a_stored_list_keeps_fields_that_a_child_does_not_show_on_the_server() {
    let owner = socket::key(1).did().to_string();
    let source = r#"
import {
  type Confidential, type Default, handler, pattern, type PatternState, type PerSpace, UI,
} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
interface Hour { part: string; note: Confidential<string, Owner> }
interface State { hours: PerSpace<Default<Hour[], []>> }
const add = handler<void, State>((_, s) => {
  const n = s.hours.length + 7;
  s.hours.push({ part: `shown${n}`, note: `secret${n}` });
});
const Day = pattern((s: PatternState<{ hours: Hour[] }>) => ({
  [UI]: <p>{s.hours.map((h) => <b>{h.part}</b>)}</p>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main><button onClick={add(s)}>Add</button><Day hours={s.hours} /></main>,
}));"#
        .replace("OWNER", &owner);
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    let result = app.fire(0, click("Add")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    for (viewer, signer) in [(0, 1), (1, 2)] {
        assert_eq!(texts(app.view(viewer), "p"), ["shown7"]);
        assert!(app.receives(signer, "shown7").await);
        assert!(!app.receives(signer, "secret7").await);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn unions_reach_text_attributes_and_reviews_as_the_characters_they_name() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI,
} from "@commonfabric/pattern-language";
type Color = "green" | "yellow";
type State = {
  on: Default<boolean, false>;
  count: Default<number, 3>;
  color: Default<Color, "green">;
  spare?: Color;
  limit?: number | string;
  saved: TrustedActionWrite<Default<string, "">, typeof save, "Save", "Card">;
};
const toggle = handler<void, State>((_, s) => {
  s.on = !s.on;
  s.color = "yellow";
  s.spare = "green";
  s.limit = s.on ? 1.5 : "few";
});
const save = handler<void, State>((_, s) => { s.saved = "saved"; });
export const Card = pattern((s: PatternState<State>) => {
  const shown = s.on ? s.count : "none";
  return {
    saved: s.saved,
    [UI]: <div>
      <p>{shown}</p>
      <i title={s.color}>{s.color}</i>
      <b title={s.spare}>{s.spare}</b>
      <em>{s.limit}</em>
      <input value={s.color} />
      <button onClick={toggle(s)}>Toggle</button>
      <section data-ui-pattern="Card" data-ui-event-integrity="Card">
        <button data-ui-action="Save" discloses={[shown, s.color]} onClick={save(s)}>Save</button>
      </section>
    </div>,
  };
});"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    let check = |view: &View, shown: &str, color: &str, spare: Option<&str>, limit: &str| {
        assert_eq!(view.one("p").text, shown);
        assert_eq!(view.one("i").text, color);
        assert_eq!(view.one("i").attributes["title"], color);
        assert_eq!(view.one("input").value, color);
        assert_eq!(view.one("b").text, spare.unwrap_or_default());
        let title = view.one("b").attributes.get("title");
        assert_eq!(title.map(String::as_str), spare);
        assert_eq!(view.one("em").text, limit);
    };
    check(app.view(0), "none", "green", None, "");
    let result = app.fire(0, click("Toggle")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    check(app.view(0), "3", "yellow", Some("green"), "1.5");

    app.submit(0, click("Save"));
    let (review, ..) = app.review(0).expect("a mounted review");
    let disclosed: Vec<_> = review["disclosed"].as_object().unwrap().values().collect();
    assert_eq!(disclosed, ["3", "yellow"]);
    app.shutdown().await;
}

#[tokio::test]
async fn ui_only_shared_click_reaches_server() {
    let (before, after) = COUNTER.split_once("return { bump,").unwrap();
    check_counter(&format!("{before}return {{{after}"), false).await;
}

#[tokio::test]
async fn an_empty_room_keeps_the_checked_scalar_and_list_count_after_a_commit() {
    let source = r#"
import {handler, pattern, present, type Default, type PatternState, type Presence, TITLE, UI} from "@commonfabric/pattern-language";
type Pin = { label: string };
interface State {
  pointer: Presence<number>;
  stored: Default<number, 2>;
  pins: Default<Pin[], []>;
}
const add = handler<void, State>((_, s) => {
  s.stored++;
  s.pins.push({ label: "New pin" });
});
export const Board = pattern((s: PatternState<State>) => ({
  [TITLE]: "Board",
  [UI]: <main>
    <b>{present(s.pointer).length}</b><span>{s.stored}</span><strong>{s.pins.length}</strong>
    <button onClick={add(s)}>Add</button>
  </main>
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let check = |app: &Harness, stored: &str, pins: &str| {
        for viewer in [0, 1] {
            let view = app.view(viewer);
            assert_eq!(view.one("b").text, "0");
            assert_eq!(view.one("span").text, stored);
            assert_eq!(view.one("strong").text, pins);
        }
    };
    check(&app, "2", "0");
    let result = app.fire(0, click("Add")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    check(&app, "3", "1");
    app.reload(1).await;
    check(&app, "3", "1");
    app.shutdown().await;
}

#[tokio::test]
async fn shared_prediction_updates_the_active_conditional_arm() {
    let source = COUNTER
        .replace("return { bump,", "return {")
        .replace(
            "count: PerSpace",
            "show: PerSpace<Default<boolean, true>>; count: PerSpace",
        )
        .replace(
            "<span>{s.count}</span>",
            "{s.show && <span>{s.count}</span>}",
        );
    check_counter(&source, false).await;
}

#[tokio::test]
async fn largest_handler_id_still_invokes_a_void_handler() {
    use commonfabric_core_compiler::*;
    let source = COUNTER.replace("return { bump,", "return {");
    let mut lock = compile(&source).updated_lock;
    *lock.handlers.active.values_mut().next().unwrap() = u32::MAX;
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source)].into(),
        lock: Some(lock),
        edits: Default::default(),
        lock_mode: LockMode::Check,
        limits: Default::default(),
    })
    else {
        panic!("expected a compiled counter")
    };
    let mut app = Harness::install(*plan, &[1, 2]).await;
    let result = app.fire(0, click("Bump")).await;
    assert_eq!(result.submission.event.unwrap().handler, u32::MAX);
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(1).one("span").text, "1");
    app.shutdown().await;
}

#[tokio::test]
async fn ui_only_preference_follows_the_principal_across_tabs_and_reload() {
    let source = COUNTER
        .replace("PerSpace", "PerUser")
        .replace("return { bump,", "return {");
    let mut app = Harness::install(compile(&source), &[1, 2, 1]).await;
    let result = app.fire(0, click("Bump")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(result.submission.predicted.one("span").text, "1");
    for i in [0, 2] {
        assert_eq!(app.view(i).one("span").text, "1");
    }
    assert_eq!(app.view(1).one("span").text, "0");
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "1");
    app.reload(1).await;
    assert_eq!(app.view(1).one("span").text, "0");
    app.shutdown().await;
}

#[tokio::test]
async fn session_refuses_response_send_only_and_repair_handlers_like_unknown_targets() {
    use commonfabric_core_ir::plan::*;

    let mut compiled = compile(&COUNTER.replace("return { bump,", "return {"));
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    let (&bound, definition) = plan.handlers.iter().next().unwrap();
    let mut private = definition.clone();
    private.bound = false;
    let [receiver, sent, repair, sender, unknown] =
        [1, 2, 3, 4, 5].map(|i| HandlerId(bound.0.wrapping_add(i)));
    // Each forbidden target would increment the same counter with the same arguments.
    for id in [receiver, sent, repair] {
        plan.handlers.insert(id, private.clone());
    }
    let request = plan
        .functions
        .iter()
        .position(|f| f.kind == FunctionKind::Pure)
        .unwrap();
    plan.effects.insert(
        EffectId(0),
        EffectDef {
            sink: "notify".into(),
            request: FunctionId(request as u32),
            response: private.argument_row_type,
            repeatable: false,
            receiver,
            request_label: LabelExpr::Dynamic,
        },
    );
    let mut send = plan.functions[private.function.0 as usize].clone();
    send.body.instructions.push(Instruction {
        result: None,
        operation: Operation::Send {
            handler: sent,
            event: ValueId(0),
        },
    });
    send.effects
        .sends
        .insert(EventTarget::Handler { handler: sent });
    private.function = FunctionId(plan.functions.len() as u32);
    private.effects = send.effects.clone();
    plan.functions.push(send);
    plan.handlers.insert(sender, private);
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    let mut app = Harness::install(compiled, &[1, 2]).await;
    for target in [unknown, receiver, sent, repair] {
        let mut submission = app.submit(0, click("Bump"));
        let event = submission.event.as_mut().unwrap();
        assert_eq!(event.handler, bound.0);
        event.handler = target.0;
        let result = app.settle(submission).await;
        assert_eq!(
            result.outcome,
            Some(Outcome::Refused {
                reason: Reason::new(ReasonClass::NotFound)
            })
        );
        assert_eq!(result.broadcasts, 0);
        for i in 0..2 {
            assert_eq!(app.view(i).one("span").text, "0");
        }
    }
    let result = app.fire(0, click("Bump")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(1).one("span").text, "1");
    app.shutdown().await;
}

const EDITOR: &str = r#"
import { handler, pattern, UI, type PatternState, type PerSession, type PerSpace, type Principal, type Default } from "@commonfabric/pattern-language";
interface State {
  draft: PerSession<Default<string, "">>;
  owner?: PerSpace<Principal>;
  published: PerSpace<Default<string, "">>;
}
const edit = handler<{ detail: { value: string } }, Pick<State, "draft">>(
  ({ detail }, s) => { s.draft = detail.value; }
);
const publish = handler<{ detail: { value: string } }, State>(({ detail }, s, { issuer }) => {
  if (s.owner === undefined) s.owner = issuer;
  if (s.owner !== issuer) throw new Error("Only the owner can publish");
  s.published = detail.value === "" ? s.draft : detail.value;
  s.draft = "";
});
export const Editor = pattern((s: PatternState<State>) => {
  const save = publish(s);
  return { [UI]: <div>
    <cf-input value={s.draft} oncf-input={edit(s)} oncf-submit={save} />
    <p>{s.published}</p>
  </div> };
});
"#;

fn edit(text: &str) -> Gesture<'_> {
    on("cf-input", "cf-input", json!({"value":text}))
}

#[tokio::test]
async fn session_edit_is_immediate_local_and_ephemeral() {
    let mut app = Harness::install(compile(EDITOR), &[1, 2]).await;
    let result = app.fire(0, edit("private")).await;
    assert!(result.submission.event.is_none());
    assert!(!result.submission.predicted.refused);
    assert_eq!(result.submission.predicted.one("cf-input").value, "private");
    assert_eq!(app.view(1).one("cf-input").value, "");
    app.reload(0).await;
    assert_eq!(app.view(0).one("cf-input").value, "");
    app.shutdown().await;
}

/// The browser cannot run this handler, because the server computes the text
/// that it replaces. The event has to carry the draft (CLIENT-53).
#[tokio::test]
async fn a_button_saves_the_optional_draft_that_a_person_typed() {
    let source = include_str!("../../../shell/test/optional-draft.fixture.tsx");
    let mut app = Harness::install(compile(source), &[1]).await;
    for (draft, stored) in [(Some("Milk"), "Milk"), (None, "No draft")] {
        if let Some(text) = draft {
            app.fire(0, edit(text)).await;
        }
        let saved = app.fire(0, click("Save draft")).await;
        assert!(
            matches!(saved.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            saved.outcome
        );
        assert_eq!(app.view(0).one("p").text, stored);
        assert_eq!(app.view(0).one("cf-input").value, "");
    }
    app.shutdown().await;
}

/// The fixture of an optional draft, for a field of one tab or of one person.
/// `save` stores the draft.
fn optional_draft(scope: &str, save: &str) -> CompiledPlan {
    let source = include_str!("../../../shell/test/optional-draft.fixture.tsx")
        .replace("type PerSession,", &format!("principalOf, type {scope},"))
        .replace("PerSession<", &format!("{scope}<"))
        .replace("((_, s) =>", "((_, s, { issuer }) =>")
        .replace(r#"s.saved = s.draft ?? "No draft";"#, save);
    assert!(source.contains(save) && source.contains(&format!("{scope}<")));
    compile(&source)
}

/// The server reads the draft of a tab from the event, and that of a person from
/// its own store.
#[tokio::test]
async fn a_condition_reads_a_present_or_absent_draft() {
    for scope in ["PerSession", "PerUser"] {
        for save in [
            r#"s.saved = s.draft !== undefined ? s.draft : "No draft";"#,
            r#"if (s.draft === undefined) s.saved = "No draft"; else s.saved = s.draft;"#,
            r#"s.saved = s.draft !== undefined && s.draft !== "" ? s.draft : "No draft";"#,
        ] {
            let mut app = Harness::install(optional_draft(scope, save), &[1, 2]).await;
            app.fire(0, edit("Milk")).await;
            for stored in ["Milk", "No draft"] {
                let saved = app.fire(0, click("Save draft")).await;
                assert!(
                    matches!(saved.outcome, Some(Outcome::Committed { .. })),
                    "{scope} {save} {stored}: {:?}",
                    saved.outcome
                );
                assert_eq!(app.view(1).one("p").text, stored, "{scope} {save}");
            }
            app.shutdown().await;
        }
    }
}

/// The event states no author for the draft. The server takes the person whose
/// session sent it (CLIENT-53).
#[tokio::test]
async fn a_draft_has_the_author_of_the_session_that_sends_it() {
    let save = r#"s.saved = s.draft === undefined ? "No draft"
      : principalOf(s.draft, "authored-by") === issuer ? s.draft : "Another author";"#;
    let mut app = Harness::install(optional_draft("PerSession", save), &[1, 2]).await;
    for (page, text) in ["Milk", "Rye"].into_iter().enumerate() {
        app.fire(page, edit(text)).await;
        let saved = app.fire(page, click("Save draft")).await;
        assert!(
            matches!(saved.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            saved.outcome
        );
        assert_eq!(app.view(page).one("p").text, text);
    }
    app.shutdown().await;
}

fn publish(text: &str) -> Gesture<'_> {
    on("cf-input", "cf-submit", json!({"value":text}))
}

#[tokio::test]
async fn everyone_writer_joining_a_live_engine_publishes_with_their_own_authorship() {
    let source = r#"
import { handler, pattern, principalOf, UI, type PatternState, type PerSpace, type Default } from "@commonfabric/pattern-language";
interface State { published: PerSpace<Default<string, "">> }
const publish = handler<{ detail: { value: string } }, State>(({ detail }, s, { issuer }) => {
  if (principalOf(detail.value, "authored-by") !== issuer) throw new Error("Wrong supplier");
  s.published = detail.value;
});
export const Editor = pattern((s: PatternState<State>) => ({
  [UI]: <div><cf-input oncf-submit={publish(s)} /><p>{s.published}</p></div>
}));
"#;

    let mut app = Harness::everyone_writes(compile(source), &[1, 2]).await;
    let delivery = app.fire(1, publish("second writer")).await;
    assert!(
        matches!(delivery.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        delivery.outcome
    );
    assert_eq!(app.view(0).one("p").text, "second writer");
    app.shutdown().await;
}

/// Only the person whose visit opens the engine is known when it installs the
/// root. Everybody else is admitted to a running one.
#[tokio::test]
async fn everyone_sees_the_defaults_of_a_page_with_user_state() {
    let plan = compile(&COUNTER.replace("PerSpace", "PerUser"));
    let mut app = Harness::everyone_writes(plan.clone(), &[1, 2, 3, 4, 5, 6]).await;
    for i in 0..6 {
        assert_eq!(app.view(i).one("span").text, "0");
    }
    let result = app.fire(3, click("Bump")).await;
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    for i in 0..6 {
        app.reload(i).await;
        let expected = if i == 3 { "1" } else { "0" };
        assert_eq!(app.view(i).one("span").text, expected);
    }
    // A new process opens the space for somebody else first.
    let app = app.restart(plan.clone(), &[6, 5, 4, 3, 2, 1]).await;
    for i in 0..6 {
        let expected = if i == 2 { "1" } else { "0" };
        assert_eq!(app.view(i).one("span").text, expected);
    }
    // Only the person who pressed the button has a row.
    let owners = app
        .stored_owners(&plan, &format!("{}/PerUser", plan.root))
        .await;
    assert_eq!(owners, [installed::id(4)]);
}

#[tokio::test]
async fn a_page_with_user_state_opens_for_everyone_who_may_only_read() {
    let plan = compile(&COUNTER.replace("PerSpace", "PerUser"));
    let mut app = Harness::everyone(Role::Reader, plan, &[1, 2, 3]).await;
    for i in 0..3 {
        assert_eq!(app.view(i).one("span").text, "0");
        app.reload(i).await;
        assert_eq!(app.view(i).one("span").text, "0");
    }
    app.shutdown().await;
}

#[tokio::test]
async fn everyone_sees_a_page_that_wishes_for_a_profile_they_do_not_have() {
    let plan = compile(
        r#"
import { type InstanceRef, isUnavailable, pattern, UI, type Default, type PatternState, type PerSpace, type Wish } from "@commonfabric/pattern-language";
interface ProfileView { profile?: { displayName: string } }
interface State { now: PerSpace<Default<number, 0>>; profile?: Wish<InstanceRef<ProfileView>, "home", "profile">; }
export const Page = pattern((s: PatternState<State>) => {
  const name = s.profile === undefined || isUnavailable(s.profile.profile) ? "nobody" : s.profile.profile?.displayName ?? "unnamed";
  return { [UI]: <div><span>{s.now}</span><p>{name}</p></div> };
});
"#,
    );
    for role in [Role::Reader, Role::Writer] {
        let mut app = Harness::everyone(role, plan.clone(), &[1, 2, 3]).await;
        for i in 0..3 {
            assert_eq!(app.view(i).one("span").text, "0");
            assert_eq!(app.view(i).one("p").text, "nobody");
            app.reload(i).await;
            assert_eq!(app.view(i).one("p").text, "nobody");
        }
        app.shutdown().await;
    }
}

/// The default of such a selection carries evidence that names its reader. A
/// person who is let in later needs that label too.
#[tokio::test]
async fn everyone_sees_that_they_have_selected_nothing_of_their_own() {
    let plan = compile(
        r#"
import { handler, pattern, UI, type Default, type PatternState, type PerSpace, type PerUser, type Principal, type RepresentsCurrentUser } from "@commonfabric/pattern-language";
interface Person { principal: Principal; name: string }
interface State { people: PerSpace<Default<Person[], []>>; me?: PerUser<RepresentsCurrentUser<Person>>; }
const join = handler<void, Pick<State, "people">>((_, s, { issuer }) => { s.people.push({ principal: issuer, name: "Ada" }); });
export const Page = pattern((s: PatternState<State>) => ({ [UI]: <div>
  <p>{s.me === undefined ? "nobody" : s.me.name}</p>
  <button type="button" onClick={join(s)}>Join</button>
</div> }));
"#,
    );
    for role in [Role::Reader, Role::Writer] {
        let app = Harness::everyone(role, plan.clone(), &[1, 2, 3]).await;
        for i in 0..3 {
            assert_eq!(app.view(i).one("p").text, "nobody");
        }
        let app = app.restart(plan.clone(), &[4, 3, 2, 1]).await;
        for i in 0..4 {
            assert_eq!(app.view(i).one("p").text, "nobody");
        }
        app.shutdown().await;
    }
}

/// The columns beside a wish can be written while there is nothing to read
/// through it.
#[tokio::test]
async fn a_page_keeps_its_state_beside_wishes_that_offer_nothing() {
    let plan = compile(
        r#"
import { handler, isUnavailable, pattern, UI, type Default, type PatternState, type PerSpace, type PerUser, type Wish } from "@commonfabric/pattern-language";
interface State {
  fruit?: Wish<string, "space", "fruit">;
  taster?: Wish<string, "home", "taster">;
  all: PerSpace<Default<number, 0>>;
  mine: PerUser<Default<number, 0>>;
}
const bump = handler<void, Pick<State, "all" | "mine">>((_, s) => { s.all = s.all + 1; s.mine = s.mine + 1; });
export const Page = pattern((s: PatternState<State>) => ({ [UI]: <div>
  <p>{s.fruit === undefined || isUnavailable(s.fruit) ? "no fruit" : s.fruit}, {s.taster === undefined || isUnavailable(s.taster) ? "no taster" : s.taster}</p>
  <span>{s.all} {s.mine}</span>
  <button type="button" onClick={bump(s)}>Bump</button>
</div> }));
"#,
    );
    let mut app = Harness::everyone_writes(plan.clone(), &[1, 2, 3]).await;
    for i in 0..3 {
        assert_eq!(app.view(i).one("p").text, "no fruit, no taster");
        assert_eq!(app.view(i).one("span").text, "0 0");
    }
    let result = app.fire(1, click("Bump")).await;
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    let app = app.restart(plan, &[3, 2, 1]).await;
    for (i, expected) in ["1 0", "1 1", "1 0"].into_iter().enumerate() {
        assert_eq!(app.view(i).one("p").text, "no fruit, no taster");
        assert_eq!(app.view(i).one("span").text, expected);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn entered_text_has_the_authenticated_supplier_and_can_be_published() {
    let source = r#"
import { handler, pattern, principalOf, UI, type PatternState, type PerSpace, type Default } from "@commonfabric/pattern-language";
interface State { published: PerSpace<Default<string, "">> }
const publish = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  if (principalOf(detail.value, "authored-by") === undefined) throw new Error("Missing supplier");
  s.published = detail.value;
});
export const Editor = pattern((s: PatternState<State>) => ({
  [UI]: <div><cf-input oncf-submit={publish(s)} /><p>{s.published}</p></div>
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let delivery = app.fire(0, publish("hello")).await;

    assert!(
        matches!(delivery.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        delivery.outcome
    );
    assert_eq!(delivery.submission.predicted.one("p").text, "hello");
    assert_eq!(app.view(1).one("p").text, "hello");
    app.reload(0).await;
    assert_eq!(app.view(0).one("p").text, "hello");
    app.shutdown().await;
}

#[tokio::test]
async fn mixed_write_clears_committed_draft_and_preserves_refused_draft() {
    check_publication(compile(EDITOR), false).await;
}

#[tokio::test]
async fn mixed_write_finalizes_a_captured_draft_even_when_the_handler_only_writes_it() {
    let source = EDITOR.replace(
        "detail.value === \"\" ? s.draft : detail.value",
        "detail.value",
    );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, edit("draft")).await;
    let result = app.fire(0, publish("sent")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "");
    assert_eq!(app.view(1).one("p").text, "sent");
    app.shutdown().await;
}

#[tokio::test]
async fn handlers_keep_their_session_writes_beside_an_input_they_do_not_use() {
    // The view shows none of these inputs, so the browser does not hold them.
    for unused in [
        "",
        "bakers: Default<Principal[], []>;",
        "place: Default<string, \"Oven 2\">;",
        "since?: number;",
    ] {
        let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession,
  type PerSpace, type Principal, UI } from "@commonfabric/pattern-language";
interface Line { text: string }
type State = {
  UNUSED
  log: PerSpace<Default<Line[], []>>;
  count: PerSession<Default<number, 0>>;
  words: PerSession<Default<string, "old">>;
};
const more = handler<void, State>((_, s) => { s.count = s.count + 1; });
const branch = handler<void, State>((_, s) => {
  if (s.count === 1) s.words = "new";
  s.count = s.count + 1;
});
const record = handler<void, State>((_, s) => {
  s.log.push({ text: `count was ${s.count}` });
  s.count = s.count + 1;
});
export const Log = pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <span>{s.count} {s.words}</span>
    <button onClick={more(s)}>More</button>
    <button onClick={branch(s)}>Branch</button>
    <button onClick={record(s)}>Record</button>
    {s.log.map((line) => <p>{line.text}</p>)}
  </main>,
}));
"#
        .replace("UNUSED", unused);
        let mut app = Harness::install(compile(&source), &[1]).await;
        for (button, shown) in [("More", "1 old"), ("Branch", "2 new")] {
            let local = app.fire(0, click(button)).await;
            assert!(!app.view(0).refused, "{unused} {button}");
            assert!(local.submission.event.is_none(), "{unused} {button}");
            assert_eq!(app.view(0).one("span").text, shown, "{unused} {button}");
        }
        for shown in ["3 new", "4 new"] {
            let recorded = app.fire(0, click("Record")).await;
            assert!(
                matches!(recorded.outcome, Some(Outcome::Committed { .. })),
                "{unused} {:?}",
                recorded.outcome
            );
            assert_eq!(app.view(0).one("span").text, shown, "{unused}");
        }
        assert!(
            app.view(0)
                .all("p")
                .map(|line| line.text.as_str())
                .eq(["count was 2", "count was 3"]),
            "{unused}"
        );
        app.shutdown().await;
    }
}

fn predicted_editor() -> CompiledPlan {
    let source = EDITOR.replace(
        r#"s, { issuer }) => {
  if (s.owner === undefined) s.owner = issuer;
  if (s.owner !== issuer) throw new Error("Only the owner can publish");"#,
        r#"s) => {
  if (s.published !== "") throw new Error("Already published");"#,
    );
    compile(&source)
}

#[tokio::test]
async fn predicted_publication_rolls_back_to_the_losing_draft() {
    // Both clients can predict the first publication from their local image.
    // Only the first submission to reach the server can claim it.
    check_publication(predicted_editor(), true).await;
}

async fn check_publication(compiled: CompiledPlan, predict: bool) {
    let mut app = Harness::install(compiled, &[1, 2]).await;
    app.fire(0, edit("first")).await;
    app.fire(1, edit("second")).await;
    assert_eq!(app.view(0).one("cf-input").value, "first");
    assert_eq!(app.view(1).one("cf-input").value, "second");

    // Keep the second request in flight while the first commits.
    let second = app.submit(1, publish(""));
    assert!(second.event.is_some());
    assert_eq!(
        second.predicted.one("cf-input").value,
        if predict { "" } else { "second" }
    );
    assert_eq!(
        second.predicted.one("p").text,
        if predict { "second" } else { "" }
    );
    let first = app.fire(0, publish("")).await;
    assert!(
        matches!(first.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        first.outcome
    );
    assert_eq!(first.broadcasts, 1);
    assert_eq!(app.view(0).one("cf-input").value, "");
    let late = app.settle(second).await;
    assert!(
        matches!(late.outcome, Some(Outcome::Refused { .. })),
        "{:?}",
        late.outcome
    );
    assert!(app.view(1).refused);
    assert_eq!(app.view(1).one("cf-input").value, "second");
    for i in 0..2 {
        assert_eq!(app.view(i).one("p").text, "first");
    }
    app.shutdown().await;
}

const POLL: &str = r#"
import { handler, pattern, UI, type PatternState, type PerSession, type PerSpace,
  type Principal, type Default, type Confidential, type CurrentPrincipal, type Verb, type WriteAuthorizedBy } from "@commonfabric/pattern-language";
interface Option { title: string; author: Principal }
interface State {
  host?: PerSpace<Principal>;
  draft: PerSession<Confidential<Default<string, "">, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
  }]>>;
  options: PerSpace<WriteAuthorizedBy<Default<Option[], []>, typeof add>>;
}
const claim = handler<void, State>((_, s, { issuer }) => {
  if (s.host === undefined) s.host = issuer;
});
const edit = handler<{ detail: { value: string } }, Pick<State, "draft">>(
  ({ detail }, s) => { s.draft = detail.value; }
);
type Submission = { detail: { value: string } };
const add: (state: State) => Verb<Submission> = handler<Submission, State>(({ detail }, s, { issuer }) => {
  if (s.host !== issuer) throw new Error("Only the host can add an option");
  const title = detail.value.trim();
  if (title === "") return;
  s.options.push({ title, author: issuer });
  s.draft = "";
});
export const Ballot = pattern((s: PatternState<State>) => {
  const submission = { value: s.draft };
  const addHere = add(s);
  return { [UI]: <div>
    <button onClick={claim(s)}>Claim</button>
    <cf-input value={s.draft} oncf-input={edit(s)} oncf-submit={addHere} />
    <button onClick={() => addHere({ detail: submission })}>Add</button>
    {s.options.map(item => <span>{item.title}</span>)}
  </div> };
});
"#;

#[tokio::test]
async fn confirmed_option_clears_only_the_committed_draft() {
    let mut app = Harness::install(compile(POLL), &[1, 2]).await;
    let claim = app.fire(0, click("Claim")).await;
    assert!(matches!(claim.outcome, Some(Outcome::Committed { .. })));
    for (actor, title) in [(0, "Noodles"), (1, "Sushi")] {
        app.fire(actor, edit(title)).await;
        let submission = app.submit(actor, publish(title));
        let event = submission.event.as_ref().expect("missing server event");
        assert!(
            event.session_values.is_empty(),
            "a blind clear sends no draft"
        );
        assert!(!submission.predicted.refused);
        assert_eq!(submission.predicted.one("cf-input").value, title);
        assert_eq!(
            submission.predicted.all("span").count(),
            if actor == 0 { 0 } else { 1 }
        );
        let result = app.settle(submission).await;
        if actor == 0 {
            assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(actor).one("cf-input").value, "");
        } else {
            assert!(matches!(result.outcome, Some(Outcome::Refused { .. })));
            assert_eq!(app.view(actor).one("cf-input").value, title);
            assert_eq!(result.broadcasts, 0);
        }
        for viewer in 0..2 {
            assert_eq!(app.view(viewer).one("span").text, "Noodles");
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn confirmed_button_clears_a_private_capture_only_after_commit() {
    let mut app = Harness::install(compile(POLL), &[1, 2]).await;
    app.fire(0, click("Claim")).await;
    app.fire(0, edit("Sushi")).await;
    let add = app.submit(0, click("Add"));
    assert_eq!(add.predicted.one("cf-input").value, "Sushi");
    assert_eq!(add.predicted.all("span").count(), 0);
    assert!(matches!(
        app.settle(add).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(1).one("span").text, "Sushi");
    assert_eq!(app.view(0).one("cf-input").value, "");

    // A successful early return has no session write to finalize.
    app.fire(0, edit("  ")).await;
    let blank = app.fire(0, click("Add")).await;
    assert!(matches!(blank.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "  ");
    assert_eq!(app.view(1).one("span").text, "Sushi");
    app.shutdown().await;
}

#[tokio::test]
async fn confirmed_option_preserves_newer_typing_on_commit_and_refusal() {
    let mut app = Harness::install(compile(POLL), &[1, 2]).await;
    app.fire(0, click("Claim")).await;
    for actor in 0..2 {
        app.fire(actor, edit("Noodles")).await;
        let submission = app.submit(actor, publish("Noodles"));
        app.fire(actor, edit("Curry")).await;
        assert_eq!(app.view(actor).one("cf-input").value, "Curry");
        let result = app.settle(submission).await;
        assert!(matches!(
            (actor, result.outcome),
            (0, Some(Outcome::Committed { .. })) | (1, Some(Outcome::Refused { .. }))
        ));
        assert_eq!(app.view(actor).one("cf-input").value, "Curry");
    }
    assert_eq!(app.view(1).one("span").text, "Noodles");
    app.shutdown().await;
}

#[tokio::test]
async fn confirmed_submission_captures_session_inputs_while_host_claim_is_pending() {
    let source = POLL
        .replace("detail.value.trim()", "s.draft.trim()")
        .replace(
            r#"Confidential<Default<string, "">, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
  }]>"#,
            r#"Default<string, "">"#,
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Noodles")).await;
    // The browser still sees an empty host when it submits the next event.
    let claim = app.submit(0, click("Claim"));
    let add = app.submit(0, publish(""));
    assert!(!add.event.as_ref().unwrap().session_values.is_empty());
    assert_eq!(add.predicted.one("cf-input").value, "Noodles");
    assert!(matches!(
        app.settle(claim).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert!(matches!(
        app.settle(add).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(0).one("cf-input").value, "");
    assert_eq!(app.view(0).one("span").text, "Noodles");
    app.shutdown().await;
}

/// A page that saves a draft, first delivered by the engine and then, because
/// it can show an answer, by the directory.
fn draft_pages() -> [String; 2] {
    let drafts = include_str!("../../../shell/test/optional-draft.fixture.tsx");
    let answers = drafts
        .replace("  handler,\n", "  generateText,\n  handler,\n")
        .replace(
            "<p>{s.saved}</p>",
            r#"<p>{s.saved}</p><b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#,
        );
    assert_ne!(answers, drafts);
    [drafts.into(), answers]
}

/// CLIENT-7: the server computes the texts from the tab's own field, and a new
/// session starts without it.
#[tokio::test]
async fn a_computed_text_shows_the_draft_of_a_tab_that_reconnects() {
    for source in draft_pages() {
        let mut app = Harness::install(compile(&source), &[1]).await;
        let shows = |app: &Harness, draft: &str| {
            assert_eq!(app.view(0).one("span").text, draft);
            assert_eq!(app.view(0).one("cf-input").value, draft);
        };
        app.fire(0, edit("Bread")).await;
        shows(&app, "Bread");
        app.reconnect(0).await;
        shows(&app, "Bread");

        // The session has the value from now on, and the tab can change it.
        app.fire(0, edit("Rolls")).await;
        shows(&app, "Rolls");
        app.reconnect(0).await;
        shows(&app, "Rolls");
        let saved = app.fire(0, click("Save draft")).await;
        assert!(matches!(saved.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(0).one("p").text, "Rolls");
        shows(&app, "");
        app.reconnect(0).await;
        shows(&app, "");

        // A new page has no draft.
        app.fire(0, edit("Bread")).await;
        app.reload(0).await;
        shows(&app, "");
        app.shutdown().await;
    }
}

/// CLIENT-7: the server can have saved and cleared the draft before the
/// connection dropped.
#[tokio::test]
async fn a_draft_that_an_unsettled_event_can_clear_is_not_given_to_a_new_session() {
    for source in draft_pages() {
        let mut app = Harness::install(compile(&source), &[1]).await;
        app.fire(0, edit("Bread")).await;
        let save = app.submit(0, click("Save draft"));
        app.reconnect(0).await;
        assert_eq!(app.view(0).one("span").text, "");
        let saved = app.settle(save).await;
        assert!(matches!(saved.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(0).one("p").text, "Bread");
        assert_eq!(app.view(0).one("span").text, "");

        // A later draft belongs to the tab again.
        app.fire(0, edit("Rolls")).await;
        app.reconnect(0).await;
        assert_eq!(app.view(0).one("span").text, "Rolls");
        app.shutdown().await;
    }
}

/// CLIENT-7: the browser learns only from the receipt that the draft was saved.
#[tokio::test]
async fn a_saved_draft_stays_away_after_the_reply_to_the_save_was_lost() {
    let [_, source] = draft_pages();
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Bread")).await;
    let save = app.submit(0, click("Save draft"));
    app.lose_reply(&save).await;
    assert_eq!(app.view(0).one("span").text, "");
    let saved = app.settle(save).await;
    assert!(matches!(saved.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "Bread");
    assert_eq!(app.resumed_values(0), Some(vec![]));
    app.shutdown().await;
}

/// CLIENT-7: another plan can use the same field for something else.
#[tokio::test]
async fn a_new_session_takes_no_draft_from_a_tab_without_the_plan() {
    let [_, source] = draft_pages();
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Bread")).await;
    app.reconnect_holding(0, vec![]).await;
    assert_eq!(app.view(0).one("span").text, "");
    app.shutdown().await;
}

/// A list of people. `person` declares one, `added` is the person that a press
/// adds, and `row` draws one.
fn people(person: &str, added: &str, row: &str) -> String {
    format!(
        r#"import {{ handler, pattern, UI, type Default, type PatternState }} from "@commonfabric/pattern-language";
interface Person {{ {person} }}
interface State {{ people: Default<Person[], []> }}
const add = handler<void, State>((_, s) => {{ s.people.push({{ {added} }}); }});
export const People = pattern((s: PatternState<State>) => ({{
  [UI]: <div>
    <button type="button" onClick={{add(s)}}>Add</button>
    {{s.people.map((person) => {row})}}
  </div>
}}));
"#
    )
}

/// Shows `first` and makes each of the `saves`, while one page is open and
/// another one has no connection. Both must show `[after the save, after one
/// more press]`.
///
/// A page keeps its rows and their positions while it has no connection
/// (CLIENT-7). The changes since then belong to the version that runs now, so a
/// page that shows another version gets the whole view (SERVER-18).
async fn pages_show_saves(first: &str, before: &str, saves: &[(&str, [&str; 2])]) -> Harness {
    let compiled = compile(first);
    let lock = compiled.updated_lock.clone();
    let app = Harness::install(compiled, &[1, 2]).await;
    // The next save extends this one. The server starts again so that the
    // views open after it.
    let mut saved = socket::save_pattern(app.addr, installed::id(7), &lock, 1, first).await;
    let mut app = app.restart(compile(first), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(1).one("div").text, before);

    for (source, after) in saves {
        let offline = app.go_offline().await;
        let (revision, lock) = saved;
        saved = socket::save_pattern(app.addr, installed::id(7), &lock, revision, source).await;
        // The save ends the connection of an open page, which connects again.
        app.ended(0).await;
        app.reconnect(0).await;
        assert_eq!(app.view(0).one("div").text, after[0]);
        let added = app.fire(0, click("Add")).await;
        assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
        app.come_back(offline).await;
        for index in 0..2 {
            assert_eq!(app.view(index).one("div").text, after[1]);
        }
    }
    app
}

#[tokio::test]
async fn a_page_shows_a_new_field_that_was_saved_while_it_had_no_connection() {
    let second = people(
        "name: string; nick?: string",
        "name: \"Grace\", nick: \"Amazing\"",
        "<b>{person.nick ?? person.name}!</b>",
    );
    let app = pages_show_saves(
        &people("name: string", "name: \"Ada\"", "<p>{person.name}</p>"),
        "AddAda",
        &[(&second, ["AddAda!", "AddAda!Amazing!"])],
    )
    .await;
    app.shutdown().await;
}

// LIFE-17: the second save brings back the first version, whose plan the pages
// still hold.
#[tokio::test]
async fn a_page_shows_an_exchange_and_its_return_that_were_saved_while_it_had_no_connection() {
    let person = "name: string; town: string";
    let first = people(
        person,
        "name: \"Ada\", town: \"London\"",
        "<p>Name {person.name} town {person.town}.</p>",
    );
    let exchanged = people(
        person,
        "name: \"Grace\", town: \"New York\"",
        "<p>Town {person.town} name {person.name}.</p>",
    );
    let turned = [
        "AddTown London name Ada.",
        "AddTown London name Ada.Town New York name Grace.",
    ];
    let both = "AddName Ada town London.Name Grace town New York.";
    let all = format!("{both}Name Ada town London.");
    let saves = [(exchanged.as_str(), turned), (first.as_str(), [both, &all])];
    let mut app = pages_show_saves(&first, "AddName Ada town London.", &saves).await;
    // A new page asks for the plan of the first version.
    app.reload(0).await;
    assert_eq!(app.view(0).one("div").text, all);
    app.shutdown().await;
}

/// The page sends session values without their labels. It therefore keeps a
/// draft that only one person may read, and the server refuses the handler.
#[tokio::test]
async fn confirmed_submission_keeps_a_confidential_session_input_in_the_browser() {
    let source = POLL
        .replace("type PerSpace,", "type PerSpace, type PerUser,")
        .replace(
            "  options: PerSpace",
            r#"  mine: PerUser<Confidential<Default<string, "">, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
  }]>>;
  options: PerSpace"#,
        )
        .replace("const title =", "s.mine = s.draft;\n  const title =");
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Noodles")).await;
    let claim = app.submit(0, click("Claim"));
    let add = app.submit(0, publish("Sushi"));
    assert!(add.event.as_ref().unwrap().session_values.is_empty());
    assert!(matches!(
        app.settle(claim).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    let refused = app.settle(add).await.outcome;
    assert!(
        matches!(refused, Some(Outcome::Refused { .. })),
        "{refused:?}"
    );
    assert_eq!(app.view(0).one("cf-input").value, "Noodles");
    app.shutdown().await;
}

#[tokio::test]
async fn guarded_edit_submits_the_visible_draft_as_an_explicit_argument() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession,
  type Principal, type RequiresOwner, UI,
} from "@commonfabric/pattern-language";
interface State {
  baker?: Principal;
  draft: PerSession<string | undefined>;
  notice: Default<string, "">;
}
const claim = handler<RequiresOwner<void>, State>((_, s, { issuer }) => {
  if (s.baker === undefined) s.baker = issuer;
});
type Edit = RequiresOwner<{ detail: { value: string } }>;
const edit = handler<Edit, State>(({ detail }, s, { issuer }) => {
  if (s.baker !== issuer) throw new Error("Only the baker can edit");
  s.draft = detail.value;
});
type Post = RequiresOwner<{ text: string }>;
const post = handler<Post, State>(({ text }, s, { issuer }) => {
  if (s.baker !== issuer) throw new Error("Only the baker can post");
  const notice = text.trim();
  if (notice === "") throw new Error("Enter a notice");
  s.notice = notice;
  s.draft = undefined;
});
export const Bakery = pattern((s: PatternState<State>) => {
  const text = s.draft ?? "";
  const send = post(s);
  return { [UI]: <div>
    <button onClick={claim(s)}>Claim</button>
    <cf-input value={text} oncf-input={edit(s)} />
    <button onClick={() => send({ text })}>Post</button>
    <p>{s.notice}</p>
  </div> };
});
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let early = app.fire(0, edit("Too early")).await;
    assert!(matches!(early.outcome, Some(Outcome::Refused { .. })));
    app.fire(0, click("Claim")).await;
    for gesture in [edit("Another baker"), click("Post")] {
        let other = app.fire(1, gesture).await;
        assert_eq!(
            other.outcome,
            Some(Outcome::Refused {
                reason: Reason::new(ReasonClass::Policy)
            })
        );
    }

    app.fire(0, edit("  ")).await;
    let blank = app.fire(0, click("Post")).await;
    assert!(matches!(blank.outcome, Some(Outcome::Refused { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "  ");
    assert_eq!(blank.broadcasts, 0);

    let edited = app.fire(0, edit("  Fresh bread  ")).await;
    assert!(matches!(edited.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "  Fresh bread  ");
    assert_eq!(app.view(1).one("cf-input").value, "");
    let posted = app.fire(0, click("Post")).await;
    let event = posted.submission.event.unwrap();
    assert!(event.session_values.is_empty());
    let args = event_arguments(&event.arguments, &LabelDictionary::new().public()).unwrap();
    let Value::Record(fields) = &*args.value else {
        panic!("Expected event arguments")
    };
    assert_eq!(*fields[&0].value, Value::Text("  Fresh bread  ".into()));
    assert!(matches!(posted.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "");
    assert_eq!(app.view(1).one("p").text, "Fresh bread");
    app.shutdown().await;
}

#[tokio::test]
async fn private_session_read_cannot_publish_to_a_shared_collection() {
    let source = POLL.replace("detail.value.trim()", "s.draft.trim()");
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, click("Claim")).await;
    app.fire(0, edit("private")).await;
    let result = app.fire(0, publish("")).await;
    assert!(matches!(result.outcome, Some(Outcome::Refused { .. })));
    assert!(result.submission.event.unwrap().session_values.is_empty());
    assert_eq!(result.broadcasts, 0);
    assert_eq!(app.view(0).one("cf-input").value, "private");
    assert_eq!(app.view(1).all("span").count(), 0);
    app.shutdown().await;
}

#[tokio::test]
async fn predicted_publication_preserves_newer_typing() {
    let mut app = Harness::install(predicted_editor(), &[1]).await;
    app.fire(0, edit("first")).await;
    let submission = app.submit(0, publish(""));
    assert_eq!(submission.predicted.one("cf-input").value, "");
    app.fire(0, edit("second")).await;
    assert_eq!(app.view(0).one("cf-input").value, "second");
    assert_eq!(app.view(0).one("p").text, "first");
    let result = app.settle(submission).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "second");
    assert_eq!(app.view(0).one("p").text, "first");
    app.shutdown().await;
}

const OWNED: &str = r#"
import { handler, pattern, UI, type PatternState, type PerSpace, type Default, type Principal } from "@commonfabric/pattern-language";
interface State {
  owner?: PerSpace<Principal>;
  count: PerSpace<Default<number, 0>>;
}
const increment = handler<void, State>((_, s, { issuer }) => {
  if (s.owner === undefined) s.owner = issuer;
  if (s.owner !== issuer) throw new Error("Only the owner can increment");
  s.count = s.count + 1;
});
export const Owned = pattern((s: PatternState<State>) => {
  const bump = increment(s);
  return { [UI]: <div>
    <span>{s.count}</span>
    <button onClick={bump}>Bump</button>
  </div> };
});
"#;

#[tokio::test]
async fn server_refuses_non_owner_without_changing_shared_state() {
    let mut app = Harness::install(compile(OWNED), &[1, 2]).await;
    let owner = app.fire(0, click("Bump")).await;
    assert!(
        matches!(owner.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        owner.outcome
    );
    assert_eq!(app.view(1).one("span").text, "1");
    let visitor = app.fire(1, click("Bump")).await;
    assert!(
        matches!(visitor.outcome, Some(Outcome::Refused { .. })),
        "{:?}",
        visitor.outcome
    );
    assert_eq!(visitor.submission.predicted.one("span").text, "1");
    assert!(!visitor.submission.predicted.refused);
    assert!(app.view(1).refused);
    assert_eq!(visitor.broadcasts, 0);
    for i in 0..2 {
        assert_eq!(app.view(i).one("span").text, "1");
    }
    app.reload(1).await;
    assert_eq!(app.view(1).one("span").text, "1");
    app.shutdown().await;
}

const LIST: &str = r#"
import { handler, pattern, UI, type PatternState, type PerSpace, type Default } from "@commonfabric/pattern-language";
interface Item { name: string; count: number }
interface State { items: PerSpace<Default<Item[], []>> }
const add = handler<{ name: string }, State>(({ name }, s) => {
  s.items.push({ name, count: 0 });
});
const increment = handler<{ item: Item }, State>(({ item }, s) => {
  if (!s.items.includes(item)) throw new Error("Unknown item");
  item.count = item.count + 1;
});
export const List = pattern((s: PatternState<State>) => {
  const insert = add(s);
  const bump = increment(s);
  return { insert, [UI]: <div>
    <button onClick={() => insert({ name: "A" })}>Add A</button>
    <button onClick={() => insert({ name: "B" })}>Add B</button>
    {s.items.map(item => <article>
      <span>{item.name}:{item.count}</span>
      <button onClick={() => bump({ item })}>Bump</button>
    </article>)}
  </div> };
});
"#;

#[tokio::test]
async fn guest_row_supplier_commits_without_optimistic_prediction() {
    let plan = compile_modules([
        ("main.tsx".into(), r#"
import { guest, handler, pattern, principalOf, UI, type PatternState, type Default } from "@commonfabric/pattern-language";
interface Item { name: string; count: number }
interface State { items: Default<Item[], []>; saved: Default<number, 0> }
interface Contract { inputs: { items: Item[] }; verbs: { bump: { item: Item } } }
const Pad = guest<Contract>({document:"./index.html",script:"./guest.js"});
const add = handler<void, State>((_, s) => { s.items.push({name:"A",count:0}); });
const save = handler<{item:Item}, State>(({item}, s) => {
    if (principalOf({choice:item}, "authored-by") === undefined) throw new Error("Missing supplier");
    s.saved = s.saved + 1;
});
export const List = pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={add(s)}>Add</button>
    <Pad items={s.items} onBump={save(s)} />
    <span>{s.saved}</span>
  </div>
}));
"#.into()),
        ("guest.js".into(), "// Guest SDK".into()),
        ("index.html".into(), "<main></main>".into()),
    ].into());
    let mut app = Harness::install(plan, &[1, 2]).await;
    for _ in 0..2 {
        assert!(matches!(
            app.fire(0, click("Add")).await.outcome,
            Some(Outcome::Committed { .. })
        ));
    }
    assert_eq!(app.view(1).one("span").text, "0");
    let result = app.guest_bump(1).await;
    // Guest verbs are ConfirmedOnly, so the predicted view stays unchanged until commit.
    assert_eq!(result.submission.predicted.one("span").text, "0");
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "1");
    assert_eq!(app.view(1).one("span").text, "1");
    app.shutdown().await;
}

#[tokio::test]
async fn guest_row_choice_commits_only_the_second_duplicate_as_its_supplier() {
    let source = LIST
        .replace("import { handler", "import { guest, principalOf, handler")
        .replace("interface State", r#"
interface Contract { inputs: { items: Item[] }; verbs: { bump: { item: Item } } }
const Pad = guest<Contract>({document:"./index.html",script:"./guest.js"});
interface State"#)
        .replace("({ item }, s) => {", r#"({ item }, s, { issuer }) => {
          if (principalOf({choice: item}, "authored-by") !== issuer) throw new Error("Wrong supplier");"#)
        .replace("<div>", "<div><Pad items={s.items} onBump={bump} />");
    let plan = compile_modules(
        [
            ("main.tsx".into(), source),
            ("guest.js".into(), "// Guest SDK".into()),
            ("index.html".into(), "<main></main>".into()),
        ]
        .into(),
    );
    let mut app = Harness::install(plan, &[1, 2]).await;
    for _ in 0..2 {
        let added = app.fire(0, click("Add A")).await;
        assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    }
    let rows = |view: &View| {
        view.all("span")
            .map(|el| el.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(app.view(1)), ["A:0", "A:0"]);
    let result = app.guest_bump(1).await;
    let event = result.submission.event.unwrap();
    assert!(event.evidence.is_none());
    let args = event_arguments(&event.arguments, &LabelDictionary::new().public()).unwrap();
    assert!(matches!(&*args.value, Value::Record(fields)
        if matches!(&*fields[&0].value, Value::Reference(Reference::Row(_)))));
    assert_eq!(rows(&result.submission.predicted), ["A:0", "A:0"]);
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(rows(app.view(0)), ["A:0", "A:1"]);
    app.reload(1).await;
    assert_eq!(rows(app.view(1)), ["A:0", "A:1"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_press_does_not_need_the_failed_value_beside_it() {
    let source = r#"import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Size = { width: number };
type Order = { name: string; loaves: number; size: Size };
type State = { orders: Default<Order[], []>; picked: Default<number, 0> };
const priced = (n: number): number => { if (n < 0) throw new Error("negative"); return n * 2; };
const add = handler<void, State>((_, s) => { s.orders.push({ name: "Rye", loaves: -1, size: { width: 7 } }); });
const pick = handler<{ size: Size }, State>(({ size }, s) => { s.picked = size.width; });
export default pattern((s: PatternState<State>) => {
  const choose = pick(s);
  return { [UI]: <main style={{ width: `${priced(s.picked - 5)}px` }}>
    <button onClick={add(s)}>Add</button>
    <span>{s.picked}</span>
    {s.orders.map((o) => <p><i>{priced(o.loaves)}</i>
      {o.name !== "" ? <button onClick={() => choose({ size: o.size })}>Pick</button> : null}</p>)}
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    // Both the style of the page and the price in the row have failed.
    for viewer in 0..2 {
        assert!(!app.view(viewer).refused);
        assert_eq!(app.view(viewer).one("i").text, "");
        assert_eq!(app.view(viewer).one("span").text, "0");
    }
    let picked = app.fire(0, click("Pick")).await;
    assert!(
        matches!(picked.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        picked.outcome
    );
    for viewer in 0..2 {
        assert_eq!(app.view(viewer).one("span").text, "7");
    }
    app.shutdown().await;
}

#[tokio::test]
async fn mapped_click_passes_the_second_row_only() {
    let mut app = Harness::install(compile(LIST), &[1, 2]).await;
    for name in ["Add A", "Add B"] {
        let added = app.fire(0, click(name)).await;
        assert!(
            matches!(added.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            added.outcome
        );
    }
    let rows = |view: &View| {
        view.all("span")
            .map(|el| el.text.clone())
            .collect::<Vec<_>>()
    };
    for i in 0..2 {
        assert_eq!(rows(app.view(i)), ["A:0", "B:0"]);
    }
    let result = app.fire(0, click("Bump").nth(1)).await;
    let event = result.submission.event.unwrap();
    let args = event_arguments(&event.arguments, &LabelDictionary::new().public()).unwrap();
    let Value::Record(fields) = &*args.value else {
        panic!("Expected event arguments")
    };
    let Value::Reference(Reference::Row(key)) = &*fields[&0].value else {
        panic!("Expected an opaque item reference")
    };
    assert_eq!(
        event.owning_row.as_deref(),
        Some(key.id.as_bytes().as_slice())
    );
    assert_eq!(result.broadcasts, 1);
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    for i in 0..2 {
        assert_eq!(rows(app.view(i)), ["A:0", "B:1"]);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn t_data_24_missing_space_export_reaches_its_guard() {
    let sheet = compile(
        r#"
import {pattern,UI,isUnavailable,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Input { fruit: Wish<string,"space","fruit"> }
export const Sheet=pattern((s:PatternState<Input>)=>({[UI]:<p>{isUnavailable(s.fruit)?"missing":"present"}</p>}));
"#,
    );
    let app = Harness::install(sheet, &[2]).await;
    assert_eq!(app.view(0).one("p").text, "missing");
    app.shutdown().await;
}

const MEMBERS: &str = r#"
import { handler, pattern, UI, type PatternState, type Default, type Members, type PerUser,
  type InstanceRef, type Verb } from "@commonfabric/pattern-language";
interface Pin { pinned: Default<boolean, false> }
const toggle = handler<void, Pin>((_, s) => { s.pinned = !s.pinned; });
export const Note = pattern((s: PatternState<Pin>) => ({
  title: "Note", toggle: toggle(s), [UI]: <strong>{s.pinned ? "Pinned" : "Note"}</strong>
}));
export const Poll = pattern((s: PatternState<Pin>) => ({
  title: "Poll", toggle: toggle(s), [UI]: <strong>{s.pinned ? "Pinned" : "Poll"}</strong>
}));
interface Card { title: string; toggle: Verb<void> }
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({
  [UI]: <div>{s.item}</div>
}));
export const Gallery = pattern((s: PatternState<Pin>) => {
  const note = Note({});
  const poll = Poll({});
  return { [UI]: <div><Adapter item={note}/><Adapter item={poll}/></div> };
});
interface Reader {
  items: Members<Card>;
  cards: Default<{name: string}[], []>;
  picking: PerUser<Default<boolean, true>>;
}
const flip = handler<void, Pick<Reader, "picking">>((_, s) => { s.picking = !s.picking; });
const send = handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });
export default pattern((s: PatternState<Reader>) => {
  const pin = send(s);
  return { [UI]: <div>
    {s.picking && <section>{s.cards.map(card => <p>{card.name}</p>)}</section>}
    <nav>{s.items.map(item =>
      <div>{item}<button type="button" onClick={() => pin({item})}>{item.title}</button></div>
    )}</nav>
    <button type="button" onClick={flip(s)}>Picker</button>
  </div> };
});
"#;

#[tokio::test]
async fn t_data_43_member_binding_and_scalar_defaults_share_a_scope() {
    let source = MEMBERS
        .replace(
            "items: Members<Card>;",
            r#"items: Members<Card>; title: Default<string, "Gallery">;"#,
        )
        .replace("<nav>", "<h1>{s.title}</h1><nav>");
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    assert_eq!(app.view(0).one("h1").text, "Gallery");
    assert_eq!(app.view(1).one("nav").text, "NoteNotePollPoll");
    assert!(matches!(
        app.fire(1, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    app.reload(0).await;
    assert_eq!(app.view(0).one("h1").text, "Gallery");
    assert_eq!(app.view(0).one("nav").text, "PinnedNotePollPoll");
    app.shutdown().await;
}

#[tokio::test]
async fn t_share_13_forwarded_verbs_require_the_actors_ownership() {
    let source = MEMBERS
        .replace(
            "type InstanceRef, type Verb",
            "type RequiresOwner, type InstanceRef, type Verb",
        )
        .replace("handler<void, Pin>", "handler<RequiresOwner<void>, Pin>");
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    let result = app.fire(1, click("Note")).await;
    assert_eq!(
        result.outcome,
        Some(Outcome::Refused {
            reason: Reason::new(ReasonClass::Policy)
        })
    );
    assert_eq!(app.view(1).one("nav").text, "NoteNotePollPoll");
    assert!(matches!(
        app.fire(0, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(1).one("nav").text, "PinnedNotePollPoll");
    app.shutdown().await;
}

#[tokio::test]
async fn forwarded_verbs_keep_the_actor_without_signing_generated_text() {
    let source = MEMBERS
        .replace("<div>{item}<button", "<div><button")
        .replace("type InstanceRef", "principalOf, type AuthoredByCurrentUser, type WriteAuthorizedBy, type InstanceRef")
        .replace("Gallery = pattern((s: PatternState<Pin>)", "Gallery = pattern((s: PatternState<{}>)")
        .replace("interface Pin {", r#"interface Pin {
          text: AuthoredByCurrentUser<WriteAuthorizedBy<Default<string, "">, typeof toggle>>;
        "#)
        .replace("s.pinned = !s.pinned;", r#"s.text = "generated";"#)
        .replace(r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            r#"<div><strong>{principalOf(s.text, "authored-by") === undefined ? s.text : "signed"}</strong>
              <button type="button" onClick={toggle(s)}>Generate</button></div>"#);
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    let provider = app.watch_provider("Note", 2).await;
    for (actor, button, expected) in [(1, "Note", "generated"), (provider, "Generate", "signed")] {
        let result = app.fire(actor, click(button)).await;
        assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(provider).one("strong").text, expected);
    }
    app.shutdown().await;
}

/// Nobody has a row of their own in the instance until they mark it. Everybody
/// sees what the instance shares, with a mark and without one.
#[tokio::test]
async fn a_page_shows_the_shared_fields_of_an_instance_without_a_personal_row() {
    const NOTE: &str = r#"
interface Marks { saved: Default<string, "Nothing saved">; mark: PerUser<Default<string, "No mark">> }
const save = handler<void, Pick<Marks, "saved">>((_, s) => { s.saved = "Shared"; });
const mark = handler<void, Pick<Marks, "mark">>((_, s) => { s.mark = "Marked"; });
export const Note = pattern((s: PatternState<Marks>) => ({
  title: "Note", toggle: save(s), [UI]: <main>
    <button onClick={save(s)}>Save</button><button onClick={mark(s)}>Mark</button>
    <b>{s.saved}</b><em>{s.mark}</em>
  </main>
}));
export const Poll"#;
    let (before, rest) = MEMBERS.split_once("export const Note").unwrap();
    let (_, after) = rest.split_once("export const Poll").unwrap();
    let mut app = Harness::members(compile(&format!("{before}{NOTE}{after}")), &[1, 2], None).await;
    let shown = |app: &Harness, viewer| {
        let view = app.view(viewer);
        (view.one("b").text.clone(), view.one("em").text.clone())
    };
    let row = |saved: &str, mark: &str| (saved.to_owned(), mark.to_owned());
    assert_eq!(shown(&app, 1), row("Nothing saved", "No mark"));
    for (button, own) in [("Save", "No mark"), ("Mark", "Marked")] {
        let result = app.fire(0, click(button)).await;
        assert!(
            matches!(result.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            result.outcome
        );
        assert_eq!(shown(&app, 0), row("Shared", own));
        assert_eq!(shown(&app, 1), row("Shared", "No mark"));
    }
    app.reload(1).await;
    assert_eq!(shown(&app, 1), row("Shared", "No mark"));
    app.shutdown().await;
}

/// The browser keeps an optional tab field of an instance that the page shows,
/// one for each tab. The instance also has an optional field that all share.
#[tokio::test]
async fn a_page_shows_an_instance_with_an_optional_draft() {
    const NOTE: &str = r#"
interface Drafts { draft: PerSession<string | undefined>; saved?: string }
const type = handler<{ detail: { value: string } }, Pick<Drafts, "draft">>(
  ({ detail }, s) => { s.draft = detail.value; });
const save = handler<void, Drafts>((_, s) => { s.saved = s.draft ?? "No draft"; s.draft = undefined; });
export const Note = pattern((s: PatternState<Drafts>) => ({
  title: "Note", toggle: save(s), [UI]: <main>
    <cf-input value={s.draft ?? ""} oncf-input={type(s)} /><em>{s.draft ?? "Nothing typed"}</em>
    <button onClick={save(s)}>Save</button><p>{s.saved ?? "Nothing saved"}</p>
  </main>
}));
export const Poll"#;
    let (before, rest) = MEMBERS.split_once("export const Note").unwrap();
    let (_, after) = rest.split_once("export const Poll").unwrap();
    let before = before.replace("type PerUser,", "type PerUser, type PerSession,");
    // The page's own list has paragraphs as well.
    let after = after.replace("<p>{card.name}</p>", "<i>{card.name}</i>");
    let source = format!("{before}{NOTE}{after}");
    // The third viewer is another tab of the first person.
    let mut app = Harness::members(compile(&source), &[1, 2, 1], None).await;
    assert_eq!(app.view(1).one("p").text, "Nothing saved");
    let typed = app.fire(0, edit("Milk")).await;
    assert!(typed.submission.event.is_none());
    assert_eq!(app.view(0).one("em").text, "Milk");
    for stored in ["Milk", "No draft"] {
        let saved = app.fire(0, click("Save")).await;
        assert!(
            matches!(saved.outcome, Some(Outcome::Committed { .. })),
            "{stored}: {:?}",
            saved.outcome
        );
        assert_eq!(app.view(0).one("em").text, "Nothing typed");
        for other in [1, 2] {
            assert_eq!(app.view(other).one("p").text, stored);
            assert_eq!(app.view(other).one("em").text, "Nothing typed");
        }
    }
    app.shutdown().await;
}

async fn mounted_members() -> Harness {
    let app = Harness::members(compile(MEMBERS), &[1, 2], None).await;
    assert_eq!(app.view(1).one("nav").text, "NoteNotePollPoll");
    app
}

#[tokio::test]
async fn member_links_follow_the_selected_provider_across_viewers() {
    let source = MEMBERS.replace(
        r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
        r#"<a href="https://example.com">{s.pinned ? "Pinned" : "Note"}</a>"#,
    );
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    assert_eq!(app.view(0).one("a").text, "Note");
    assert!(matches!(
        app.fire(1, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    for i in 0..2 {
        assert_eq!(app.view(i).one("a").text, "Pinned");
    }
    app.shutdown().await;
}

#[tokio::test]
async fn opaque_member_tracks_provider_commits_across_viewers_and_reload() {
    let mut app = mounted_members().await;
    let provider = app.watch_provider("Note", 2).await;
    assert_eq!(app.view(provider).one("strong").text, "Note");
    for (actor, expected) in [(0, "Pinned"), (1, "Note")] {
        let result = app.fire(actor, click("Note")).await;
        assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(provider).one("strong").text, expected);
        for i in 0..2 {
            assert_eq!(
                app.view(i).one("nav").text,
                format!("{expected}NotePollPoll")
            );
        }
        app.reload(1).await;
        assert_eq!(
            app.view(1).one("nav").text,
            format!("{expected}NotePollPoll")
        );
    }
    app.shutdown().await;
}

#[tokio::test]
async fn unmounting_the_picker_keeps_the_selected_member_bound() {
    let mut app = mounted_members().await;
    assert_eq!(app.view(0).one("section").text, "CardCard");
    app.fire(0, click("Picker")).await;
    assert_eq!(app.view(0).all("section").count(), 0);
    assert_eq!(app.view(1).one("section").text, "CardCard");
    assert_eq!(app.view(0).one("nav").text, "NoteNotePollPoll");
    app.reload(0).await;
    assert_eq!(app.view(0).one("nav").text, "NoteNotePollPoll");
    app.fire(0, click("Picker")).await;
    assert_eq!(app.view(0).one("section").text, "CardCard");
    app.shutdown().await;
}

#[tokio::test]
async fn opaque_member_uses_only_the_viewers_own_partition() {
    let private = MEMBERS.replace(
        "pinned: Default<boolean, false>",
        "pinned: PerUser<Default<boolean, false>>",
    );
    let mut app = Harness::members(compile(&private), &[1, 2], None).await;
    let result = app.fire(0, click("Note")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    for (viewer, expected) in [(0, "PinnedNotePollPoll"), (1, "NoteNotePollPoll")] {
        assert_eq!(app.view(viewer).one("nav").text, expected);
        app.reload(viewer).await;
        assert_eq!(app.view(viewer).one("nav").text, expected);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn direct_provider_edit_reaches_only_the_authorized_member_viewer() {
    let direct = MEMBERS.replacen(
        "<strong>{s.pinned ? \"Pinned\" : \"Note\"}</strong>",
        r#"<button type="button" onClick={toggle(s)}>{s.pinned ? "Pinned" : "Note"}</button>"#,
        1,
    );
    let mut app = Harness::members(compile(&direct), &[1, 2], Some(1)).await;
    let provider = app.watch_provider("Note", 1).await;
    let result = app.fire(provider, click("Note")).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(provider).one("button").text, "Pinned");
    for (viewer, expected) in [(0, "PinnedNotePollPoll"), (1, "NoteNotePollPoll")] {
        assert_eq!(app.view(viewer).one("nav").text, expected);
        app.reload(viewer).await;
        assert_eq!(app.view(viewer).one("nav").text, expected);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn reviewed_owner_write_consumes_one_durable_claim() {
    reviewed_commit(Reception::Export).await;
}

#[tokio::test]
async fn reviewed_session_write_uses_the_browser_partition() {
    reviewed_commit(Reception::Session).await;
}

#[tokio::test]
async fn t_label_38_t_client_24_template_review_commits_once_over_the_socket() {
    reviewed_commit(Reception::Template).await;
}

#[tokio::test]
async fn t_client_24_disclosed_title_changed_before_commit() {
    reviewed_commit(Reception::Rename).await;
}

#[tokio::test]
async fn t_client_67_template_checks_the_exact_signed_component_record() {
    reviewed_commit(Reception::Input).await;
}

enum Reception {
    Export,
    Session,
    Template,
    Rename,
    Input,
}

async fn reviewed_commit(case: Reception) {
    let reviewed = !matches!(case, Reception::Export | Reception::Session);
    let session = matches!(case, Reception::Session);
    let rename = matches!(case, Reception::Rename);
    let component = matches!(case, Reception::Input);
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
    use commonfabric_core_abi::space::{Nonce, Review};
    use commonfabric_core_exec::{cfc::ReviewTarget, client::session_key};
    use commonfabric_core_ir::{bundle::content_hash, plan::atom_kind};
    use commonfabric_core_server::{
        auth::Auth,
        http::serve_directory,
        protocol::{ClientMessage, EventMessage, ServerMessage},
    };
    use commonfabric_core_store::{
        binding::{SourceFiles, SourcePlan, Store},
        labels::{ConsumedClaim, LabelStore},
    };
    use futures_util::{SinkExt, StreamExt};
    use socket::{hex, key};
    use tokio_tungstenite::tungstenite::Message;
    async fn exchange(socket: &mut socket::Socket, bytes: Vec<u8>) -> Vec<u8> {
        socket.send(Message::Binary(bytes.into())).await.unwrap();
        socket.next().await.unwrap().unwrap().into_data().to_vec()
    }
    let source = r#"import {pattern,handler,type PatternState,type Default,type Cfc,type CurrentPrincipal,type TrustedActionWriteWithIntegrity} from "@commonfabric/pattern-language";
    type State={saved:Cfc<TrustedActionWriteWithIntegrity<Default<string,"">,typeof save,"Save","SaveSurface",["SaveSurface"]>,{ownerPrincipal:CurrentPrincipal}>};
    const save=handler<{},State>((_,s)=>{s.saved="saved";});
    export default pattern((s:PatternState<State>)=>({save:save(s),saved:s.saved}));"#;
    let source = if reviewed {
        r#"import {pattern,handler,UI,type PatternState,type Default,type Cfc,type CurrentPrincipal,type TrustedActionWrite} from "@commonfabric/pattern-language";
        type State={title:Default<string,"Room">; notes:TrustedActionWrite<{text:string}[],typeof save,"Save","Room">;saved:Cfc<TrustedActionWrite<Default<string,"">,typeof save,"Save","Room">,{ownerPrincipal:CurrentPrincipal}>};
        const save=handler<{},State>((_,s)=>{s.saved="saved";s.notes.push({text:"one"});});
        export default pattern((s:PatternState<State>)=>({save:save(s),saved:s.saved,[UI]:<div>{s.title}<button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} onClick={save(s)}>Save</button></div>}));"#
    } else {
        source
    };
    let scoped;
    let source = if session {
        scoped = source
            .replace("type Cfc,", "type Cfc,type PerSession,")
            .replace("saved:Cfc<", "saved:PerSession<Cfc<")
            .replace("CurrentPrincipal}>", "CurrentPrincipal}>>");
        scoped.as_str()
    } else {
        source
    };
    let component_source;
    let source = if component {
        component_source = source
            .replace("import {pattern,", "import {pattern,principalOf,")
            .replace(
                "handler<{},State>((_,s)=>{s.saved=\"saved\";",
                r#"handler<{detail:{value:string}},State>(({detail},s,{issuer})=>{
                    if (principalOf(detail.value,"authored-by") !== issuer) throw new Error("Missing supplier");
                    s.saved=detail.value;"#,
            )
            .replace(
                "<button data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Save\" discloses={[s.title]} onClick={save(s)}>Save</button>",
                "<cf-input data-ui-pattern=\"Room\" data-ui-event-integrity=\"Room\" data-ui-action=\"Save\" discloses={[s.title]} oncf-submit={save(s)} />",
            );
        component_source.as_str()
    } else {
        source
    };
    let renamed;
    let source = if rename {
        renamed = source.replace("s.notes.push", r#"s.title="Renamed";s.notes.push"#);
        renamed.as_str()
    } else {
        source
    };
    let compiled = compile(source);
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let (&verb, export) = plan.interface.verbs.iter().next().unwrap();
    let (relation, template) = if reviewed {
        (
            *plan.relations.keys().next().unwrap(),
            hex(&commonfabric_core_ir::plan::template_hash(
                plan.templates.values().next().unwrap(),
            )
            .unwrap()),
        )
    } else {
        let (&relation, contract) = plan
            .relations
            .iter()
            .find_map(|(id, r)| {
                let policy = r.fields.values().next()?.write_ceiling?;
                Some((
                    id,
                    plan.policies[&policy]
                        .condition(atom_kind::UI_ACTION)?
                        .ui_contract()?,
                ))
            })
            .unwrap();
        (
            relation,
            ReviewTarget::template_hash(export.handler, &contract),
        )
    };
    let action = if reviewed { "0" } else { "Save" };
    let binding = if reviewed { export.handler.0 } else { verb.0 };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("public")).unwrap();
    if session {
        use commonfabric_core_ir::plan::Scope;
        use commonfabric_core_server::{exec_core::Bootstrap, http::PlanAssets};

        assert_eq!(plan.relations[&relation].scope, Scope::PerSession);
        let path = root.join(format!("{}.plan", hex(&compiled.plan_hash)));
        std::fs::write(&path, &compiled.plan_bytes).unwrap();
        installed::seed(
            root,
            7,
            &plan,
            PlanAssets::load(&[path]).unwrap(),
            &[1, 2],
            Bootstrap {
                inputs: bundle::singleton_inputs(&compiled.updated_lock),
                ..Default::default()
            },
        );
    } else {
        installed::synthetic(root, 7, &plan);
        installed::writer(root, 7, 2);
    }
    let db = installed::path(root, 7);
    let mut store = Store::open(&db).unwrap();
    if session {
        assert!(store.installation(plan.header.lineage).unwrap().is_some());
    }
    let instance = *store
        .configured_instance(plan.header.lineage)
        .unwrap()
        .as_bytes();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &files.record("compiler-1").unwrap(),
            Some(&files),
        )
        .unwrap();
    let position = store
        .reader()
        .unwrap()
        .read(|s| Ok(s.image_positions()?.space_position))
        .unwrap();
    store.park().unwrap();
    let space = installed::id(7);
    let hash = hex(&compiled.plan_hash);
    let mut replay = None;
    let mut accepted = None;
    let mut committed_evidence = Vec::new();
    let mut denied = None;
    let inputs = if component {
        json!({"0":"detail"})
    } else {
        json!({})
    };
    let signed = if component {
        json!({"detail":"saved"})
    } else {
        json!({})
    };
    for restart in [false, true] {
        let settings =
            serde_json::from_value(json!({"max_unspent_reviews":2,"reviewed_actions": [{
                "kind": if reviewed { "template" } else { "verb" },
                "plan": hash, "verb": binding, "template": template,
                "action": action, "purpose": "save", "inputs": inputs
            }]}))
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            root.join("public"),
            Auth::new(key(99), Default::default()).unwrap(),
            root.join("spaces"),
            settings,
            Default::default(),
            async {
                let _ = done.await;
            },
        ));
        for signer in if restart { vec![1] } else { vec![2, 1] } {
            let mut ws = socket::authenticate(addr, 7, signer).await;
            if reviewed {
                use commonfabric_core_server::protocol::{SubscribeMessage, ViewWindow};
                let subscribe = ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id: 1,
                    space: space.to_vec(),
                    instance: instance.to_vec(),
                    view: plan.templates.values().next().unwrap().view.0,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 1,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: true,
                    session_values: vec![],
                });
                let reply = exchange(&mut ws, subscribe.encode().unwrap()).await;
                let first = ServerMessage::decode(&reply).unwrap();
                assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
            }
            let invoke = async |ws: &mut socket::Socket, n: u8, evidence: Option<Vec<u8>>| {
                let mounted = reviewed && n != 12;
                let arguments = if component {
                    use commonfabric_core_store::schema::Value;
                    let text = Value::text(&"saved".into());
                    let detail = match n {
                        13 => text,
                        14 => Value::Record([(1, text)].into()),
                        15 => Value::Record([(0, text), (1, Value::Unit)].into()),
                        16 => Value::Record([(0, Value::text(&"other".into()))].into()),
                        _ => Value::Record([(0, text)].into()),
                    };
                    commonfabric_core_abi::space::arguments(&[(0, detail)].into()).unwrap()
                } else {
                    vec![0; 4]
                };
                let m = EventMessage {
                    space: space.to_vec(),
                    instance: instance.to_vec(),
                    handler: if mounted { binding } else { verb.0 },
                    client_event_id: vec![n; 32],
                    plan: mounted.then_some(compiled.plan_hash),
                    created_at_ms: now() as f64,
                    arguments,
                    evidence,
                    session_values: if mounted { vec![0; 4] } else { vec![] },
                    owning_row: None,
                    dependencies: vec![],
                };
                let reply = exchange(ws, ClientMessage::Event(m).encode().unwrap()).await;
                let ServerMessage::Frame(frame) = ServerMessage::decode(&reply).unwrap() else {
                    panic!("expected a receipt")
                };
                frame.outcomes[0].kind.clone()
            };
            if restart {
                assert!(
                    matches!(invoke(&mut ws,9,replay.take()).await,Outcome::Refused{reason} if reason.class()==ReasonClass::Evidence)
                );
                continue;
            }
            let request = Review {
                request_id: 5,
                space_id: space,
                verb_id: binding,
            };
            let request = if reviewed {
                request.encode_template(
                    instance,
                    commonfabric_core_abi::space::TemplateReview {
                        owning_row: instance,
                        template_hash: commonfabric_core_ir::plan::template_hash(
                            plan.templates.values().next().unwrap(),
                        )
                        .unwrap(),
                        action_node: 0,
                        positions: commonfabric_core_server::protocol::Positions {
                            space: position,
                            user: None,
                        },
                    },
                )
            } else {
                request.encode_pattern(instance)
            }
            .unwrap();
            let owner = if reviewed {
                hex(&instance)
            } else {
                let partition = if session {
                    u32::from_le_bytes(installed::id(signer)[..4].try_into().unwrap()).max(1)
                } else {
                    0
                };
                hex(session_key(instance, relation, partition).id.as_bytes())
            };
            let digest = if reviewed {
                hex(&content_hash(br#"[["0","Room"]]"#))
            } else {
                hex(&content_hash(b"[]"))
            };
            let nonce = Nonce::decode(&exchange(&mut ws, request.clone()).await)
                .unwrap()
                .nonce;
            let spare = Nonce::decode(&exchange(&mut ws, request.clone()).await)
                .unwrap()
                .nonce;
            assert_ne!(spare, nonce);
            if reviewed {
                let busy = exchange(&mut ws, request.clone()).await;
                assert!(
                    matches!(ServerMessage::decode(&busy).unwrap(),ServerMessage::Refusal(r) if matches!(r.reason,commonfabric_core_server::protocol::Refusal::Busy{..}))
                );
            }
            let sign_for = |action: &str, surface: &str, nonce: [u8; 32], instance: [u8; 32]| {
                let payload = json!({
                    "plan_hash": hash, "template_hash": surface, "action_node": action,
                    "instance": hex(&instance), "owning_row": owner,
                    "positions": {"space": position}, "disclosed_digest": digest,
                    "user_inputs": signed, "nonce": hex(&nonce), "gesture_time": now()
                })
                .to_string();
                let signature = key(signer)
                    .try_sign(
                        &commonfabric_core_kernel::trusted::SignedGesture::to_be_signed(&payload),
                    )
                    .unwrap()
                    .to_vec();
                commonfabric_core_kernel::trusted::SignedGesture {
                    payload,
                    key: key(signer).public_key().to_vec(),
                    signature,
                }
                .encode_evidence()
            };
            let sign = |a: &str, t: &str| sign_for(a, t, nonce, instance);
            let proof = sign(action, &template);
            if signer == 2 {
                denied = Some(nonce);
                let outcome = invoke(&mut ws, 3, Some(proof)).await;
                assert!(
                    matches!(&outcome,Outcome::Refused{reason} if reason.class()==ReasonClass::Policy),
                    "{outcome:?}"
                );
                continue;
            }
            if reviewed {
                let tool = invoke(&mut ws, 12, Some(proof.clone())).await;
                assert!(matches!(tool, Outcome::Refused { .. }), "{tool:?}");
            }
            if component {
                // The wire schema rejects unknown fields before evidence is checked.
                for (n, expected) in [
                    (13, ReasonClass::Evidence),
                    (14, ReasonClass::Invalid),
                    (15, ReasonClass::Invalid),
                    (16, ReasonClass::Evidence),
                ] {
                    let outcome = invoke(&mut ws, n, Some(proof.clone())).await;
                    assert!(
                        matches!(&outcome,Outcome::Refused{reason} if reason.class() == expected),
                        "{n} {outcome:?}"
                    );
                }
            }
            for (n, input) in [
                (4, None),
                (10, Some(sign_for(action, &template, nonce, [77; 32]))),
                (5, Some(sign("Other", &template))),
                (6, Some(sign(action, &hex(&[8; 32])))),
                (7, Some(proof.clone())),
                (8, Some(proof.clone())),
            ] {
                let outcome = invoke(&mut ws, n, input).await;
                if n == 7 {
                    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
                } else {
                    assert!(
                        matches!(&outcome,Outcome::Refused{reason} if reason.class()==ReasonClass::Evidence),
                        "{n} {outcome:?}"
                    );
                }
            }
            accepted = Some(nonce);
            committed_evidence = proof.clone();
            if reviewed {
                let other = invoke(
                    &mut ws,
                    11,
                    Some(sign_for(action, &template, spare, instance)),
                )
                .await;
                if rename {
                    assert!(
                        matches!(&other,Outcome::Refused{reason} if reason.class()==ReasonClass::Evidence),
                        "{other:?}"
                    );
                } else {
                    assert!(matches!(other, Outcome::Committed { .. }), "{other:?}");
                }
                // Leave a valid, unspent challenge in this session at shutdown.
                let pending = Nonce::decode(&exchange(&mut ws, request).await)
                    .unwrap()
                    .nonce;
                replay = Some(sign_for(action, &template, pending, instance));
            } else {
                replay = Some(proof);
            }
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let store = Store::open(&db).unwrap();
        assert!(committed_evidence.len() < 6_000);
        let retained = store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let head = snapshot.image_positions()?;
                for n in 1..=head.batch {
                    let batch =
                        commonfabric_core_store::log::read_batch(snapshot, head.generation, n)?
                            .unwrap();
                    if batch.events.iter().any(|event| {
                        event.outcome.applied()
                            && event.evidence.as_ref() == Some(&committed_evidence)
                    }) {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
            .unwrap();
        assert!(retained);
        assert!(
            LabelStore::open(&store)
                .unwrap()
                .is_consumed(&ConsumedClaim {
                    class: 0,
                    id: accepted.unwrap()
                })
        );
        assert!(
            !LabelStore::open(&store)
                .unwrap()
                .is_consumed(&ConsumedClaim {
                    class: 0,
                    id: denied.unwrap()
                })
        );
        store.park().unwrap();
    }
}

#[path = "support/connectors.rs"]
mod connectors;

#[tokio::test]
async fn llm_example_mounts_with_an_empty_draft_and_no_pending_answer() {
    let source = include_str!("../../../../patterns/examples/llm/main.tsx");
    let app = Harness::install(compile(source), &[1]).await;
    let view = app.view(0);
    assert_eq!(view.one("h2").text, "LLM Test");
    assert_eq!(view.one("input").value, "");
    assert_eq!(view.all("progress").count(), 0);
    app.shutdown().await;
}

#[tokio::test]
async fn mounted_generation_joins_the_response_for_the_current_question() {
    let source = r#"
import {generateText, handler, pattern, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
type Chat = {question: Default<string, "">};
const ask = handler<{detail: {value: string}}, Chat>(({detail}, s) => {
  s.question = detail.value;
});
export default pattern((s: PatternState<Chat>) => {
  const reply = generateText({prompt: s.question});
  return {[UI]: <div>
    <cf-input oncf-submit={ask(s)} />
    <p>{reply.pending ? "waiting" : reply.error ?? reply.result ?? "idle"}</p>
  </div>};
});
"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    assert_eq!(app.view(0).one("p").text, "idle");
    for (question, status) in [("Hello", "MissingPayer"), ("", "idle")] {
        let delivery = app.fire(0, publish(question)).await;
        assert!(matches!(delivery.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(0).one("p").text, status);
    }
    app.shutdown().await;
}

/// The server loads a page that waits for a generated answer without the rows
/// that its viewer may not read. A total on that page still needs all of them.
#[tokio::test]
async fn a_total_beside_a_generated_answer_needs_every_row() {
    let source = r#"
import {generateText, handler, listWithSkip, pattern, UI, type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerSession} from "@commonfabric/pattern-language";
type Own = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}];
interface Review { text: string }
type State = {
  draft: PerSession<Confidential<Default<string, "">, Own>>;
  reviews: AllowListingSkip<Confidential<Default<Review[], []>, Own>>;
  samples: Default<Review[], []>;
};
const edit = handler<{detail: {value: string}}, State>(({detail}, s) => {
  s.draft = detail.value;
});
const add = handler<{text: Confidential<string, Own>}, State>(({text}, s) => {
  s.reviews.push({text});
});
const sample = handler<void, State>((_, s) => {
  s.samples.push({text: "Sample"});
});
export default pattern((s: PatternState<State>) => ({[UI]: <div>
  <cf-input oncf-submit={edit(s)} />
  <button onClick={() => add(s)({text: s.draft})}>Send</button>
  <button onClick={sample(s)}>Sample</button>
  <ul>{listWithSkip(s.reviews).map((r) => <li>{r.text} {r.text.length}</li>)}</ul>
  <p>TOTAL</p>
  <b>{generateText({prompt: ""}).result ?? "idle"}</b>
</div>}));
"#;
    // What the page shows below the list, its text for the author of the review,
    // and whether a viewer who may not read the review gets the page.
    for (total, shown, admitted) in [
        ("none", "none", true),
        ("{s.reviews.length}", "1", false),
        (
            "{s.reviews.reduce((n, r) => n + r.text.length, 0)}",
            "9",
            false,
        ),
        ("{s.samples.length}", "1", true),
    ] {
        let source = source.replace("TOTAL", total);
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        app.leave().await;
        app.fire(0, publish("Too sweet")).await;
        for button in ["Send", "Sample"] {
            let delivery = app.fire(0, click(button)).await;
            assert!(
                matches!(delivery.outcome, Some(Outcome::Committed { .. })),
                "{total}: {:?}",
                delivery.outcome
            );
        }
        assert_eq!(app.view(0).one("li").text, "Too sweet 9", "{total}");
        assert_eq!(app.view(0).one("p").text, shown, "{total}");
        assert_eq!(app.refusal(1).await, None, "{total}");
        assert_eq!(app.refusal(2).await.is_none(), admitted, "{total}");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_mounted_response_and_an_array_field_refresh_together() {
    let source = r#"
import {generateText,handler,pattern,UI,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type Chat = {question: Default<string, "">; history: PerUser<Default<string[], []>>};
const ask = handler<{detail: {value: string}}, Chat>(({detail}, s) => {
  s.question = detail.value;
  s.history = s.history.concat([detail.value]);
});
export default pattern((s: PatternState<Chat>) => {
  const reply = generateText({prompt: s.question});
  return {[UI]: <div>
    <cf-input oncf-submit={ask(s)} />
    <p>{reply.error ?? reply.result ?? "idle"}</p>
    {s.history.map(item => <span>{item}</span>)}
  </div>};
});
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("p").text, "idle");
    assert_eq!(app.view(0).all("span").count(), 0);
    for question in ["Hello", "Again"] {
        let delivery = app.fire(0, publish(question)).await;
        assert!(matches!(delivery.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(0).one("p").text, "MissingPayer");
    }
    assert_eq!(app.view(1).one("p").text, "MissingPayer");
    assert_eq!(app.view(1).all("span").count(), 0);
    let view = app.view(0);
    let history: Vec<_> = view.all("span").map(|item| item.text.as_str()).collect();
    assert_eq!(history, ["Hello", "Again"]);
    app.shutdown().await;
}

struct DemandServer {
    ready: commonfabric_core_server::launch::Ready,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
    service: tokio::net::TcpListener,
    instance: [u8; 32],
    site: commonfabric_core_exec::outbox::derived::Site,
}

async fn serve_demand(
    root: &std::path::Path,
    source: &str,
    compiled: &CompiledPlan,
    name: &str,
    connector: serde_json::Value,
) -> DemandServer {
    install_source(root, source, compiled);
    serve_requests(root, compiled, name, connector).await
}

/// Installs a pattern together with the source that it was compiled from.
fn install_source(root: &std::path::Path, source: &str, compiled: &CompiledPlan) {
    use commonfabric_core_store::binding::{SourceFiles, SourcePlan, Store};

    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    installed::synthetic(root, 7, &plan);
    let mut store = Store::open(installed::path(root, 7)).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &files.record("compiler-1").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
}

/// Serves an installed pattern whose requests go to the returned listener.
async fn serve_requests(
    root: &std::path::Path,
    compiled: &CompiledPlan,
    name: &str,
    connector: serde_json::Value,
) -> DemandServer {
    serve_ceiling(root, compiled, name, connector, vec![]).await
}

/// Like `serve_requests`, for a listener that may receive what the readers in
/// `ceiling` may read.
async fn serve_ceiling(
    root: &std::path::Path,
    compiled: &CompiledPlan,
    name: &str,
    connector: serde_json::Value,
    ceiling: commonfabric_core_kernel::Confidentiality,
) -> DemandServer {
    use commonfabric_core_exec::outbox::derived::Site;
    use commonfabric_core_ir::plan::PlanHash;
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_server::launch;
    use commonfabric_core_store::{
        binding::Store,
        labels::{Grant, LabelStore},
    };
    use commonfabric_core_verify::InstalledPlan;
    use socket::{hex, key};
    use tokio::net::TcpListener;

    let sink = [7; 32];
    // A test can serve several versions of a pattern after each other.
    let grant = compiled.plan_hash;
    std::fs::create_dir_all(root.join("public")).unwrap();
    let mut store = Store::open(installed::path(root, 7)).unwrap();
    let lineage = decode_executable(&compiled.plan_bytes)
        .unwrap()
        .header
        .lineage;
    let instance = *store.configured_instance(lineage).unwrap().as_bytes();
    // A link names only plans that come before it.
    let links = compiled.links.iter();
    let links = links.map(|link| (&link.plan_bytes, link.plan_hash));
    let mut plans: Vec<InstalledPlan> = vec![];
    for (bytes, hash) in links.chain([(&compiled.plan_bytes, compiled.plan_hash)]) {
        let imports: Vec<_> = plans.iter().collect();
        let plan = InstalledPlan::install_with_imports(bytes, PlanHash(hash), &imports);
        plans.push(plan.unwrap());
    }
    let (mut sites, mut bindings) = (vec![], vec![]);
    for plan in &plans {
        let verified = plan.verified();
        let mut rules = verified.executable().rules.iter();
        let Some((&rule, _)) =
            rules.find(|(_, rule)| matches!(rule.trigger, RuleTrigger::Demand { .. }))
        else {
            continue;
        };
        let site = Site::from_plan(&verified, instance, rule, name).unwrap();
        bindings.push(json!({
            "plan_hash":hex(&verified.hash().0), "effect":rule.0, "name":name,
            "site":hex(&site.call_site.0), "grant":hex(&grant), "lifetime_ms":60000,
            "demand_installer":key(1).did().to_string()
        }));
        sites.push(site);
    }
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Default::default())?;
            tx.intern_class(commonfabric_core_kernel::Label {
                confidentiality: ceiling.clone(),
                ..Default::default()
            })?;
            tx.record_grant(Grant {
                id: grant,
                resource: sink,
                kind: "send".into(),
                grantee: Atom::User(key(1).did().to_string()),
                deadline: None,
            })?;
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = json!([{
        "space":key(7).did().as_str(), "credential_file":"http.json",
        "url":format!("http://{}/",service.local_addr().unwrap()), "sink_id":hex(&sink),
        "connector":connector, "timeout_ms":60000, "max_response_bytes":4096,
        "idempotent":true, "repeatable":true, "bindings":bindings, "ceiling":ceiling
    }]);
    connectors::credential(
        root,
        "http.json",
        &format!("http://{}", service.local_addr().unwrap()),
        "test-token",
    );
    let options = connectors::deployment(root, config);
    let (ready, started) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(launch::serve(
        root.join("server.json"),
        options,
        Some(ready),
    ));

    let Ok(ready) = started.await else {
        panic!("{:?}", task.await);
    };
    DemandServer {
        ready,
        task,
        service,
        instance,
        site: sites.pop().unwrap(),
    }
}

fn has_text(rows: &[u8], text: &str) -> bool {
    let encoded: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    rows.windows(encoded.len()).any(|w| w == encoded)
}

const GENERATION: &str = r#"
import {generateText,handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type Chat = {question: Default<string, "">};
const ask = handler<void, Chat>((_, s) => {
  s.question = s.question === "" ? "hello" : "later";
});
export default pattern((s: PatternState<Chat>) => {
  const reply = generateText({prompt: s.question});
  return {
    ask: ask(s),
    [UI]: <div>
      <button onClick={ask(s)}>Ask</button>
      <p>{reply.pending ? "pending" : reply.error ?? reply.result ?? "idle"}</p>
    </div>
  };
});
"#;

#[tokio::test]
async fn generation_follows_a_changed_question_only_while_subscribed() {
    exercise_generation(GENERATION).await;
}

#[tokio::test]
async fn editor_generation_follows_a_changed_question_only_while_subscribed() {
    let source = GENERATION
        .replace("type Default", "type Text,type Default")
        .replace(
            "type Chat = {",
            r#"type Chat = {body: Default<Text, "abc">;"#,
        )
        .replace("<button", "<cf-code-editor $value={s.body}/><button");
    exercise_generation(&source).await;
}

// The nonempty initial prompt has no reader until the list is visible.
// The first request must use the prompt that mounts the list.
const NESTED_GENERATION: &str = r#"
import {generateText,handler,pattern,UI,type Text,type Default,type PatternState} from "@commonfabric/pattern-language";
type Chat = {
  question: Default<string, "idle">;
  body: Default<Text, "abc">;
  history: Default<{item:string}[], []>;
};
const ask = handler<void, Chat>((_, s) => {
  s.question = s.question === "idle" ? "hello" : "later";
  s.history.push({item: "posted"});
});
export default pattern((s: PatternState<Chat>) => {
  const reply = generateText({prompt: s.question});
  return {
    ask: ask(s),
    [UI]: <div>
      <cf-code-editor $value={s.body}/>
      <button onClick={ask(s)}>Ask</button>
      {s.question === "idle" ? <span>{s.question}</span> : (
        <section>{s.history.map((h) =>
          <p>{h.item}: {reply.pending ? "pending" : reply.error ?? reply.result ?? "idle"}</p>
        )}</section>
      )}
    </div>
  };
});
"#;

#[tokio::test]
async fn nested_generation_follows_only_the_visible_list_in_an_editor() {
    exercise_generation(NESTED_GENERATION).await;
}

#[tokio::test]
async fn nested_generation_follows_only_the_visible_list_in_a_directory() {
    let source = NESTED_GENERATION
        .replace("type Text,", "")
        .replace(r#"body: Default<Text, "abc">;"#, "")
        .replace("<cf-code-editor $value={s.body}/>", "");
    exercise_generation(&source).await;
}

/// Reads the page of a plan that has an input for a response. The tests of the
/// engine say how the plan was made.
#[tokio::test]
async fn a_plan_that_reads_a_response_through_an_input_shows_its_page() {
    use commonfabric_core_ir::plan::{PlanHash, executable_hash};
    let source = include_str!("../../exec/tests/fixtures/response-input/main.tsx");
    let lock = include_str!("../../exec/tests/fixtures/response-input/root.lock");
    let digits = include_str!("../../exec/tests/fixtures/response-input/plan.hex");
    let digits = digits.split_whitespace().collect::<String>();
    let mut compiled = compile(source);
    compiled.plan_bytes = (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
        .collect();
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let hash = PlanHash(executable_hash(&plan).unwrap().0);
    assert_ne!(compiled.plan_hash, hash.0);
    compiled.plan_hash = hash.0;
    compiled.updated_lock = commonfabric_core_compiler::PlanLock::parse(lock).unwrap();
    let page = compiled.updated_lock.views.active["entry#default.[UI]"];

    let dir = tempfile::tempdir().unwrap();
    let connector = json!({"http":{"methods":["GET"]}});
    let served = serve_demand(dir.path(), source, &compiled, "http", connector).await;
    let (_browser, first) =
        socket::connect_view(served.ready.address, 7, hash, 1, false, page).await;
    for text in ["/api/example", "waiting", "no error"] {
        assert!(has_text(&first.rows, text), "{text}");
    }
    served.ready.stop.send(()).unwrap();
    served.task.await.unwrap().unwrap();
}

async fn exercise_generation(source: &str) {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::protocol::{
        ClientMessage, SubscribeMessage, UnsubscribeMessage, ViewWindow,
    };
    use commonfabric_core_server::{launch, protocol::ServerMessage};
    use futures_util::SinkExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::Message;

    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        site,
        ..
    } = serve_demand(
        dir.path(),
        source,
        &compiled,
        "model",
        json!({"model":{"default":"small","allowed":["small"]}}),
    )
    .await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    let click = |browser: &socket::Socket, id, handler| {
        let mut event = socket::browser_event(browser, 7, hash, &[id; 32]);
        event.handler = HandlerId(handler);
        event.arguments.clear();
        Message::Binary(Core::encode_event(&event).unwrap().into())
    };
    {
        let (mut browser, first) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
        assert!(has_text(&first.rows, "idle"));
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        if !plan.interface.text_editors.is_empty() {
            use commonfabric_core_abi::collaborative::{Action, Delivery, Editor, Request, Update};
            use futures_util::StreamExt;

            let (&view, holes) = plan.interface.text_editors.iter().next().unwrap();
            let request = Request {
                editor: Editor {
                    sub_id: first.sub_id,
                    view: view.0,
                    hole: holes.keys().next().unwrap().0,
                },
                action: Action::Snapshot,
            };
            browser
                .send(Message::Binary(request.encode().unwrap().into()))
                .await
                .unwrap();
            let bytes = browser.next().await.unwrap().unwrap().into_data();
            assert_eq!(
                Delivery::decode(&bytes).unwrap().update,
                Update::Snapshot {
                    version: 0,
                    value: "abc".encode_utf16().collect(),
                }
            );
        }
        // The same question is visible in two mounted views.
        let second = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 2,
            request_id: 43,
            space: installed::id(7).to_vec(),
            instance: browser.instance.to_vec(),
            view: ui,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        browser
            .send(Message::Binary(second.encode().unwrap().into()))
            .await
            .unwrap();
        assert!(
            matches!(socket::receive(&mut browser).await, ServerMessage::First(m) if m.sub_id == 2)
        );
        let ask = click(&browser, 1, lock.handlers.active["entry#ask"]);
        browser.send(ask).await.unwrap();
        let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
            panic!("Expected a question update")
        };
        assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
        assert_eq!(frame.deltas.len(), 2);
        assert!(frame.deltas.iter().all(|d| has_text(&d.delta, "pending")));

        let (mut stream, _) = service.accept().await.unwrap();
        let mut request = vec![];
        while !request.ends_with(b"}") {
            assert!(request.len() < 4096);
            assert!(stream.read_buf(&mut request).await.unwrap() > 0);
        }
        assert!(request.starts_with(b"POST / HTTP/1.1"));
        assert!(request.ends_with(br#"{"model":"small","prompt":"hello"}"#));
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\
              Connection: close\r\n\r\n{\"text\":\"done\"}",
            )
            .await
            .unwrap();
        drop(stream);
        loop {
            let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
                panic!("Expected a generation update")
            };
            if frame.deltas.iter().any(|d| has_text(&d.delta, "done")) {
                assert_eq!(frame.deltas.len(), 2);
                assert!(frame.deltas.iter().all(|d| has_text(&d.delta, "done")));
                break;
            }
        }

        // The same socket can still invoke the exported verb after unmount.
        for sub_id in [1, 2] {
            let end = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id });
            browser
                .send(Message::Binary(end.encode().unwrap().into()))
                .await
                .unwrap();
        }
        let verb = lock.exports.active[&format!("verb:{}.ask", compiled.root)];
        let ask = click(&browser, 2, verb);
        browser.send(ask).await.unwrap();
        let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
            panic!("Expected an unmounted verb receipt")
        };
        assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
        assert!(frame.deltas.is_empty());
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store =
        commonfabric_core_store::binding::Store::open(installed::path(dir.path(), 7)).unwrap();
    let responses = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(site.relation))
        .unwrap();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        service.into_std().unwrap().accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

/// Answers each prompt with its text in angle brackets. The prompt "slow"
/// waits for `release`, and the prompt "fails" gets a server error.
async fn answer_prompts(
    service: tokio::net::TcpListener,
    prompts: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    release: std::sync::Arc<tokio::sync::Notify>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut calls = tokio::task::JoinSet::new();
    loop {
        let (mut stream, _) = service.accept().await.unwrap();
        let prompts = prompts.clone();
        let release = release.clone();
        calls.spawn(async move {
            let mut request = vec![];
            while !request.ends_with(b"}") {
                assert!(request.len() < 4096);
                assert!(stream.read_buf(&mut request).await.unwrap() > 0);
            }
            let start = request.iter().position(|&b| b == b'{').unwrap();
            let body: serde_json::Value = serde_json::from_slice(&request[start..]).unwrap();
            let prompt = body["prompt"].as_str().unwrap().to_owned();
            prompts.lock().unwrap().push(prompt.clone());
            if prompt == "slow" {
                release.notified().await;
            }
            let status = if prompt == "fails" {
                "500 Error"
            } else {
                "200 OK"
            };
            let answer = json!({"text": format!("<{prompt}>")}).to_string();
            let length = answer.len();
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {length}\r\nConnection: close\r\n\r\n{answer}"
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
        });
    }
}

/// A pattern whose `fill` verb adds a review for each text, then one at a time.
fn reviews(texts: &[String], body: &str) -> String {
    let texts = json!(texts);
    format!(
        r#"
import {{generateText,handler,once,pattern,UI,type Default,type PatternState}} from "@commonfabric/pattern-language";
interface Review {{ text: string; topic?: string }}
interface State {{ reviews: Default<Review[], []> }}
const fill = handler<void, State>((_, s) => {{
  const texts = s.reviews.length === 0 ? {texts} : ["one more"];
  for (const text of texts) s.reviews.push({{text}});
}});
const edit = handler<void, State>((_, s) => {{
  const review = s.reviews.find((review) => review.text === "slow");
  if (review) review.text = "edited";
}});
const classify = handler<{{review: Review; topic: string}}, State>(({{review, topic}}, s) => {{
  review.topic = topic;
}});
export default pattern((s: PatternState<State>) => {{ {body} }});
"#
    )
}

fn model() -> serde_json::Value {
    json!({"model":{"default":"small","allowed":["small"]}})
}

/// Returns the size of each commit that sent requests, in commit order.
fn request_commits(
    root: &std::path::Path,
    site: &commonfabric_core_exec::outbox::derived::Site,
) -> Vec<usize> {
    use commonfabric_core_store::{binding::Store, outbox::Outbox, schema::Value};

    let store = Store::open(installed::path(root, 7)).unwrap();
    let responses = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(site.relation))
        .unwrap();
    let mut commits = std::collections::BTreeMap::<u64, usize>::new();
    for row in responses {
        let Value::Bytes(id) = &row.fields[&5] else {
            panic!("missing request id")
        };
        let request = Outbox::lookup(&store, id.as_slice().try_into().unwrap())
            .unwrap()
            .unwrap();
        *commits.entry(request.batch).or_default() += 1;
    }
    commits.into_values().collect()
}

#[tokio::test]
async fn t_effect_9_one_commit_requests_an_answer_for_each_of_fifty_rows() {
    assert_eq!(answers_for_a_viewer(50).await, [50, 1]);
}

#[tokio::test]
async fn rows_over_the_rate_are_asked_for_when_the_next_interval_starts() {
    assert_eq!(answers_for_a_viewer(100).await, [64, 36, 1]);
}

/// Shows an answer for each of `count` rows, then adds one row. Nothing but
/// the clock and the answers can cause a request after each click.
async fn answers_for_a_viewer(count: usize) -> Vec<usize> {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::{launch, protocol::ServerMessage};
    use futures_util::SinkExt;
    use std::collections::BTreeSet;
    use tokio_tungstenite::tungstenite::Message;

    let texts: Vec<_> = (0..count).map(|n| format!("review {n:03}")).collect();
    let source = reviews(
        &texts,
        r#"
  return {
    fill: fill(s),
    [UI]: <div>
      <button onClick={fill(s)}>Fill</button>
      {s.reviews.map((review) => {
        const answer = generateText({prompt: review.text});
        return <p>{answer.pending ? "pending" : answer.error ?? answer.result ?? "idle"}</p>;
      })}
    </div>
  };
"#,
    );
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        site,
        ..
    } = serve_demand(
        dir.path(),
        &source,
        &compiled,
        "model",
        json!({"model":{"default":"small","allowed":["small"]}}),
    )
    .await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    let prompts = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let service = tokio::spawn(answer_prompts(service, prompts.clone(), Default::default()));
    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    {
        let (mut browser, _) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
        for (click, expected) in [(1, count), (2, count + 1)] {
            let mut event = socket::browser_event(&browser, 7, hash, &[click; 32]);
            event.handler = HandlerId(lock.handlers.active["entry#fill"]);
            event.arguments.clear();
            browser
                .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
                .await
                .unwrap();
            let mut shown = BTreeSet::new();
            while shown.len() < if click == 1 { count } else { 1 } {
                let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
                    panic!("Expected an update")
                };
                let prompts = prompts.lock().unwrap();
                let new = if click == 1 {
                    &prompts[..]
                } else {
                    &prompts[count.min(prompts.len())..]
                };
                for prompt in new {
                    let answer = format!("<{prompt}>");
                    if frame.deltas.iter().any(|d| has_text(&d.delta, &answer)) {
                        shown.insert(answer);
                    }
                }
            }
            assert_eq!(prompts.lock().unwrap().len(), expected);
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    service.abort();
    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.last().unwrap(), "one more");
    assert_eq!(prompts.iter().collect::<BTreeSet<_>>().len(), count + 1);
    request_commits(dir.path(), &site)
}

/// Runs a verb from a connection that has ended its only subscription.
async fn run_verb(addr: std::net::SocketAddr, compiled: &CompiledPlan, name: &str, nonce: u8) {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::protocol::{ClientMessage, ServerMessage, UnsubscribeMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    let (mut browser, first) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
    let end = ClientMessage::Unsubscribe(UnsubscribeMessage {
        sub_id: first.sub_id,
    });
    browser
        .send(Message::Binary(end.encode().unwrap().into()))
        .await
        .unwrap();
    let mut event = socket::browser_event(&browser, 7, hash, &[nonce; 32]);
    event.handler = HandlerId(lock.exports.active[&format!("verb:{}.{name}", compiled.root)]);
    event.arguments.clear();
    browser
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
    // The view can send an update before its subscription ends.
    let frame = loop {
        let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
            panic!("Expected a receipt")
        };
        if !frame.outcomes.is_empty() {
            break frame;
        }
    };
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
}

/// Opens the pattern's view and waits until it has shown every text.
async fn wait_for_texts(addr: std::net::SocketAddr, compiled: &CompiledPlan, texts: &[String]) {
    use commonfabric_core_ir::plan::PlanHash;
    use commonfabric_core_server::protocol::ServerMessage;

    let ui = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let hash = PlanHash(compiled.plan_hash);
    let (mut browser, first) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
    let mut missing: Vec<_> = texts.iter().collect();
    missing.retain(|text| !has_text(&first.rows, text));
    while !missing.is_empty() {
        let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
            panic!("Expected a stored topic")
        };
        missing.retain(|text| !frame.deltas.iter().any(|d| has_text(&d.delta, text)));
    }
}

async fn wait_for_prompts(prompts: &std::sync::Mutex<Vec<String>>, count: usize) {
    let arrive = async {
        while prompts.lock().unwrap().len() < count {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let limit = std::time::Duration::from_secs(60);
    if tokio::time::timeout(limit, arrive).await.is_err() {
        panic!("{} of {count} prompts", prompts.lock().unwrap().len());
    }
}

/// Stores each answer, or its error, in the review that it was made from.
/// The view shows only stored fields, so it asks for no answer.
const STORE_TOPICS: &str = r#"
  const save = classify(s);
  return {
    fill: fill(s),
    edit: edit(s),
    save,
    waiting: s.reviews.map((review) => {
      const answer = generateText({prompt: review.text});
      const topic = answer.error ? `error ${answer.error}` : answer.result;
      const event = topic ? {review, topic} : undefined;
      return once(save, event, review.text).pending;
    }),
    [UI]: <div>{s.reviews.map((review) => <p>{review.topic ?? "none"}</p>)}</div>
  };
"#;

#[tokio::test]
async fn a_rule_stores_an_answer_for_each_row_with_no_viewer() {
    use commonfabric_core_server::launch;
    use std::collections::BTreeSet;

    // More rows than the requests of one interval.
    const COUNT: usize = 6;
    let texts: Vec<_> = (0..COUNT).map(|n| format!("review {n:03}")).collect();
    let limited = STORE_TOPICS.replace(
        "{prompt: review.text}",
        "{prompt: review.text, maxRequests: 4}",
    );
    let source = reviews(&texts, &limited);
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        site,
        ..
    } = serve_demand(dir.path(), &source, &compiled, "model", model()).await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    let prompts = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let service = tokio::spawn(answer_prompts(service, prompts.clone(), Default::default()));
    for (nonce, count) in [(1, COUNT), (2, COUNT + 1)] {
        run_verb(addr, &compiled, "fill", nonce).await;
        wait_for_prompts(&prompts, count).await;
        let topics: Vec<_> = prompts
            .lock()
            .unwrap()
            .iter()
            .map(|prompt| format!("<{prompt}>"))
            .collect();
        wait_for_texts(addr, &compiled, &topics).await;
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    service.abort();
    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), COUNT + 1);
    assert_eq!(prompts.iter().collect::<BTreeSet<_>>().len(), COUNT + 1);
    assert_eq!(request_commits(dir.path(), &site), [4, 2, 1]);
}

#[tokio::test]
async fn a_rule_stores_a_failure_and_drops_the_answer_of_an_edited_row() {
    use commonfabric_core_server::launch;
    use commonfabric_core_store::{binding::Store, schema::Value};

    let texts = ["slow", "fails", "fine"].map(String::from);
    let source = reviews(&texts, STORE_TOPICS);
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        ..
    } = serve_demand(dir.path(), &source, &compiled, "model", model()).await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    let prompts = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let release = std::sync::Arc::<tokio::sync::Notify>::default();
    let service = tokio::spawn(answer_prompts(service, prompts.clone(), release.clone()));
    run_verb(addr, &compiled, "fill", 1).await;
    // One failed call does not hold back the answer of another row.
    let error = "error Closed".to_owned();
    wait_for_texts(addr, &compiled, &["<fine>".into(), error.clone()]).await;
    run_verb(addr, &compiled, "edit", 2).await;
    wait_for_texts(addr, &compiled, &["<edited>".into()]).await;
    release.notify_one();
    // The late answer is applied before this review's request is sent.
    run_verb(addr, &compiled, "fill", 3).await;
    wait_for_texts(addr, &compiled, &["<one more>".into()]).await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    service.abort();

    let mut prompts = prompts.lock().unwrap().clone();
    prompts.sort();
    assert_eq!(prompts, ["edited", "fails", "fine", "one more", "slow"]);
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let relation = commonfabric_core_store::schema::RelationKey {
        lineage: plan.header.lineage,
        relation: commonfabric_core_ir::plan::RelationId(
            compiled.updated_lock.relations.active["entry#default.reviews"],
        ),
    };
    let rows = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(relation))
        .unwrap();
    let mut topics: Vec<_> = rows
        .iter()
        .flat_map(|row| row.fields.values())
        .filter_map(|value| match value {
            Value::Text(text) => String::from_utf8(text.clone()).ok(),
            _ => None,
        })
        .filter(|text| text.starts_with('<') || text.starts_with("error"))
        .collect();
    topics.sort();
    assert_eq!(topics, ["<edited>", "<fine>", "<one more>", &error]);
}

/// Installs a pattern whose `Card` elements show the answers that `view` asks
/// for, adds two rows, and waits for each of `answers`.
async fn elements_show_answers(view: &str, answers: &'static [&'static str]) {
    let source = format!(
        r#"
import {{generateText,handler,pattern,UI,type Default,type PatternState}} from "@commonfabric/pattern-language";
interface State {{ texts: Default<{{text: string}}[], []> }}
const fill = handler<void, State>((_, s) => {{
  for (const text of ["first", "second"]) s.texts.push({{text}});
}});
const Card = pattern((s: PatternState<{{topic: string}}>) => ({{[UI]: <p>{{s.topic}}</p>}}));
export default pattern((s: PatternState<State>) => ({{
  [UI]: <div><button onClick={{fill(s)}}>Fill</button>{view}</div>
}}));
"#
    );
    let compiled = compile(&source);
    let dir = Harness::seed(&compiled, &[1]);
    let DemandServer {
        ready,
        task,
        service,
        ..
    } = serve_requests(dir.path(), &compiled, "model", model()).await;
    let prompts = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let service = tokio::spawn(answer_prompts(service, prompts.clone(), Default::default()));
    let server = (ready.address, ready.stop, task);
    let mut app = Harness::open(dir, compiled, &[1], server).await;
    app.fire(0, click("Fill")).await;
    for answer in answers {
        app.wait(0, |view| view.all("p").any(|p| p.text == *answer))
            .await;
    }
    app.shutdown().await;
    service.abort();
    assert_eq!(prompts.lock().unwrap().len(), answers.len());
}

#[tokio::test]
async fn an_element_shows_the_answer_that_its_parent_requested() {
    let view = r#"<Card topic={
      generateText({prompt: s.texts.length > 0 ? "count" : ""}).result ?? "pending"
    } />"#;
    elements_show_answers(view, &["<count>"]).await;
}

#[tokio::test]
async fn an_element_in_a_list_shows_the_answer_its_parent_requested() {
    let view = r#"{s.texts.map((row) => {
      const answer = generateText({prompt: row.text});
      return <Card topic={answer.result ?? answer.error ?? "pending"} />;
    })}"#;
    elements_show_answers(view, &["<first>", "<second>"]).await;
}

#[tokio::test]
async fn compiled_fetch_subscribes_to_the_author_output() {
    let source = r#"import {pattern,fetchText,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{path:Default<string,"/read">}>)=>{
 const page=fetchText({url:s.path,maxRequests:1});
 return {answer:page.result ?? "waiting", [UI]:<p>{page.pending ? "pending" : page.result ?? "idle"}</p>};
});"#;
    let dir = tempfile::tempdir().unwrap();
    subscribed_answer(
        dir.path(),
        source,
        json!({"http":{"methods":["GET"]}}),
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
        "hello",
    )
    .await;
}

#[tokio::test]
async fn a_pattern_receives_a_listed_response_header_and_no_other() {
    use commonfabric_core_server::launch;

    let source = r#"import {pattern,fetch,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
export default pattern((s:PatternState<{path:Default<string,"/read">}>)=>{
 const page=fetch({url:s.path,maxRequests:1,responseHeaders:["Link"]});
 const response=page.result;
 const answer=response === undefined ? "waiting" : `${response.status} ${response.text} ${response.headers.get("Link") ?? "last"}`;
 return {answer, [UI]:<p>{page.pending ? "pending" : answer}</p>};
});"#;
    let dir = tempfile::tempdir().unwrap();
    subscribed_answer(
        dir.path(),
        source,
        json!({"http":{"methods":["GET"],"response_headers":["Link","Retry-After"]}}),
        b"HTTP/1.1 404 Not Found\r\nLink: </next>\r\nRetry-After: unasked\r\nX-Other: unlisted\r\nSet-Cookie: private\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
        "404 hello </next>",
    )
    .await;

    // The store holds the response with the one header.
    let space = installed::path(dir.path(), 7);
    let stored: Vec<u8> = std::fs::read_dir(space.parent().unwrap())
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.is_file())
        .flat_map(|path| std::fs::read(path).unwrap())
        .collect();
    let holds = |text: &str| {
        stored
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    assert!(holds(r#"{"headers":{"link":"</next>"},"status":404}"#));
    for absent in ["unasked", "unlisted", "private"] {
        assert!(!holds(absent), "{absent}");
    }

    // The server does not start if the list names a cookie.
    let path = dir.path().join("server.json");
    let config = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, config.replace("Retry-After", "Set-Cookie")).unwrap();
    let options = launch::Options {
        base: dir.path().to_owned(),
        ..Default::default()
    };
    let error = launch::serve(path, options, None).await.unwrap_err();
    assert!(error.to_string().contains("\"Set-Cookie\""), "{error}");
}

/// A rename in the lock lets a request continue the table of a removed one
/// (PLAN-12). A person who could read the old answers there still cannot read an
/// answer to a private prompt.
#[tokio::test]
async fn a_private_answer_stays_private_in_the_table_of_an_earlier_public_request() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
    };
    use commonfabric_core_kernel::Atom;

    let source = |request: &str| {
        format!(
            r#"import {{generateText,handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState}} from "@commonfabric/pattern-language";
type Private<T>=Confidential<T,readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}]>;
type State={{topic:Default<string,"public">;secret:Private<Default<string,"">>}};
const hide=handler<void,State>((_,s)=>{{s.secret="private";}});
export default pattern((s:PatternState<State>)=>{{
 {request}
 return {{hide:hide(s),answer:page.error ?? page.result ?? "waiting",[UI]:<p>Page</p>}};
}});"#
        )
        .replace("page", if request.contains("secret") { "hidden" } else { "open" })
    };
    let public = source("const page=generateText({prompt:s.topic});");
    let private = source("const page=generateText({prompt:s.secret});");
    let first = compile(&public);
    let lock = first.updated_lock.to_json().unwrap();
    assert!(lock.contains("const:open/"));
    let lock = PlanLock::parse(&lock.replace("const:open/", "const:hidden/")).unwrap();
    let CompileResponse::Analyzed {
        executable: Some(second),
        ..
    } = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), private.clone())].into(),
        lock: Some(lock.clone()),
        edits: Default::default(),
        lock_mode: LockMode::Update,
        limits: Default::default(),
    })
    else {
        panic!("the private request compiles")
    };
    let row = |compiled: &CompiledPlan, name: &str| {
        let relations = &compiled.updated_lock.relations.active;
        *relations
            .iter()
            .find(|(path, _)| path.contains(name))
            .unwrap()
            .1
    };
    assert_eq!(row(&first, "const:open/"), row(&second, "const:hidden/"));

    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), &public, &first);
    installed::writer(dir.path(), 7, 2);
    let owner = vec![vec![Atom::User(socket::key(1).did().to_string())]];
    let view = first.updated_lock.views.active[&format!("{}.answer", first.root)];

    let server = serve_ceiling(dir.path(), &first, "model", model(), owner.clone()).await;
    answer_prompt(&server, view, "public", "an open answer").await;
    let (_reader, before) = read_answer(&server, view, 2).await;
    assert!(shows(&before, "an open answer"), "{before:?}");
    let address = server.ready.address;
    socket::save_pattern(address, installed::id(7), &lock, 1, &private).await;
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();

    let server = serve_ceiling(dir.path(), &second, "model", model(), owner).await;
    run_verb(server.ready.address, &second, "hide", 9).await;
    answer_prompt(&server, view, "private", "a hidden answer").await;
    let (_reader, after) = read_answer(&server, view, 2).await;
    assert!(shows(&after, "Denied"), "{after:?}");
    assert!(!shows(&after, "a hidden answer"), "{after:?}");
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();
}

/// Subscribes a person to one view and returns the first reply.
async fn read_answer(
    server: &DemandServer,
    view: u32,
    signer: u8,
) -> (
    socket::Socket,
    commonfabric_core_server::protocol::ServerMessage,
) {
    use commonfabric_core_server::protocol::{ClientMessage, SubscribeMessage, ViewWindow};
    use futures_util::SinkExt;

    let mut ws = signed_socket(server.ready.address, signer).await;
    let message = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: installed::id(7).to_vec(),
        instance: server.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    ws.send(tokio_tungstenite::tungstenite::Message::Binary(
        message.encode().unwrap().into(),
    ))
    .await
    .unwrap();
    let reply = socket::receive(&mut ws).await;
    (ws, reply)
}

fn shows(message: &commonfabric_core_server::protocol::ServerMessage, text: &str) -> bool {
    use commonfabric_core_server::protocol::ServerMessage;

    match message {
        ServerMessage::First(first) => has_text(&first.rows, text),
        ServerMessage::Frame(frame) => frame.deltas.iter().any(|d| has_text(&d.delta, text)),
        _ => false,
    }
}

/// Answers the next model request, which must have `prompt`, and waits until the
/// owner sees the answer in `view`.
async fn answer_prompt(server: &DemandServer, view: u32, prompt: &str, text: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
    let (mut ws, mut message) = read_answer(server, view, 1).await;
    let accepted = tokio::time::timeout(LIMIT, server.service.accept()).await;
    let Ok(Ok((mut stream, _))) = accepted else {
        let state = tokio::time::timeout(LIMIT, socket::receive(&mut ws)).await;
        panic!("no request for {prompt}: {message:?} {state:?}")
    };
    let mut request = vec![];
    while !request.ends_with(b"}") {
        assert!(stream.read_buf(&mut request).await.unwrap() > 0);
    }
    let start = request.iter().position(|&b| b == b'{').unwrap();
    let body: serde_json::Value = serde_json::from_slice(&request[start..]).unwrap();
    assert_eq!(body["prompt"], prompt);
    let reply = json!({ "text": text }).to_string();
    let length = reply.len();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{reply}"
    );
    stream.write_all(reply.as_bytes()).await.unwrap();
    while !shows(&message, text) {
        let next = tokio::time::timeout(LIMIT, socket::receive(&mut ws)).await;
        message = next.unwrap_or_else(|_| panic!("the last message was {message:?}"));
    }
}

async fn subscribed_answer(
    root: &std::path::Path,
    source: &str,
    connector: serde_json::Value,
    peer_response: &[u8],
    expected: &str,
) {
    use commonfabric_core_server::{launch, protocol::ServerMessage};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let compiled = compile(source);
    let views = &compiled.updated_lock.views.active;
    let answer = views[&format!("{}.answer", compiled.root)];
    let ui = views[&format!("{}.[UI]", compiled.root)];
    let DemandServer {
        ready,
        task,
        service,
        instance,
        ..
    } = serve_demand(root, source, &compiled, "http", connector).await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    {
        use commonfabric_core_server::protocol::{ClientMessage, SubscribeMessage, ViewWindow};
        use futures_util::SinkExt;
        let mut ws = signed_socket(addr, 1).await;
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 42,
            space: installed::id(7).to_vec(),
            instance: instance.to_vec(),
            view: answer,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        ws.send(tokio_tungstenite::tungstenite::Message::Binary(
            subscribe.encode().unwrap().into(),
        ))
        .await
        .unwrap();
        let response = socket::receive(&mut ws).await;
        let ServerMessage::First(first) = response else {
            panic!("{response:?}")
        };
        assert!(has_text(&first.rows, "waiting"));
        let (mut stream, _) = service.accept().await.unwrap();
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            assert!(request.len() < 4096);
            assert!(stream.read_buf(&mut request).await.unwrap() > 0);
        }
        assert!(request.starts_with(b"GET /read HTTP/1.1"));
        let hash = commonfabric_core_ir::plan::PlanHash(compiled.plan_hash);
        let (mut browser, mounted) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
        assert!(has_text(&mounted.rows, "pending"));
        stream.write_all(peer_response).await.unwrap();
        drop(stream);
        let mut position = first.positions.space;
        while position < first.positions.space + 2 {
            let ServerMessage::Frame(frame) = socket::receive(&mut ws).await else {
                panic!("expected a position update")
            };

            let delta = &frame.deltas[0];
            assert_eq!(delta.sub_id, 1);
            position = delta.positions.space;
            if position == first.positions.space + 2 {
                assert!(has_text(&delta.delta, expected));
            }
        }
        assert_eq!(position, first.positions.space + 2);
        let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
            panic!("expected the browser's response")
        };
        assert!(has_text(&frame.deltas[0].delta, expected));

        // A new subscriber reads the settled value even if this interval
        // has no request budget left.
        let mut reopened = signed_socket(addr, 1).await;
        reopened
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                subscribe.encode().unwrap().into(),
            ))
            .await
            .unwrap();
        let ServerMessage::First(cached) = socket::receive(&mut reopened).await else {
            panic!("expected the cached response")
        };
        assert_eq!(cached.positions.space, position);
        assert!(has_text(&cached.rows, expected));
        let (_browser, remounted) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
        assert_eq!(remounted.positions.space, position);
        assert!(has_text(&remounted.rows, expected));
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

// STORE-64. The row of an answer that left the history shows an error, and
// the page can ask again.
#[tokio::test]
async fn a_lost_answer_ends_the_wait_of_its_row() {
    lost_answer("Notes", false).await;
}

// LIFE-98. The answer waits until the row's plan runs again.
#[tokio::test]
async fn a_lost_answer_waits_while_the_plan_of_its_row_is_refused() {
    lost_answer("Remarks", true).await;
}

/// Loses the history of a request before its answer comes. A server that
/// refuses the plan can take the answer first. `label` gives each plan a hash
/// of its own.
async fn lost_answer(label: &str, refused: bool) {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::{launch, protocol::ServerMessage};
    use commonfabric_core_store::{binding::Store, log::trim_batch_log};
    use commonfabric_core_verify::REFUSED;
    use futures_util::SinkExt;
    use std::time::Duration;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        time::timeout,
    };
    use tokio_tungstenite::tungstenite::Message;

    const LIMIT: Duration = Duration::from_secs(60);
    async fn asked(service: &TcpListener) -> TcpStream {
        let (mut stream, _) = timeout(LIMIT, service.accept()).await.unwrap().unwrap();
        let mut request = vec![];
        while !request.ends_with(b"}") {
            assert!(stream.read_buf(&mut request).await.unwrap() > 0);
        }
        stream
    }
    async fn answer(mut stream: TcpStream) {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\
              Connection: close\r\n\r\n{\"text\":\"done\"}";
        stream.write_all(reply).await.unwrap();
    }
    async fn shows(browser: &mut socket::Socket, text: &str) {
        let update = async {
            loop {
                let ServerMessage::Frame(frame) = socket::receive(browser).await else {
                    panic!("Expected an update")
                };
                if frame.deltas.iter().any(|d| has_text(&d.delta, text)) {
                    break;
                }
            }
        };
        timeout(LIMIT, update).await.expect(text);
    }

    let source = GENERATION
        .replace(
            r#"question: Default<string, "">"#,
            r#"question: Default<string, "">; notes: Default<string, "">"#,
        )
        .replace(
            "export default",
            "const note = handler<void, Chat>((_, s) => { s.notes = \"written\"; });\nexport default",
        )
        .replace(
            "<p>",
            &format!("<button onClick={{note(s)}}>{label}: {{s.notes}}</button>\n      <p>"),
        );
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        ..
    } = serve_demand(
        dir.path(),
        &source,
        &compiled,
        "model",
        json!({"model":{"default":"small","allowed":["small"]}}),
    )
    .await;
    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    let click = |browser: &socket::Socket, id, name| {
        let mut event = socket::browser_event(browser, 7, hash, &[id; 32]);
        event.handler = HandlerId(lock.handlers.active[name]);
        event.arguments.clear();
        Message::Binary(Core::encode_event(&event).unwrap().into())
    };
    let (mut browser, _) = socket::connect_view(ready.address, 7, hash, 1, false, ui).await;
    let ask = click(&browser, 1, "entry#ask");
    browser.send(ask).await.unwrap();
    shows(&mut browser, "pending").await;
    let held = asked(&service).await;
    let note = click(&browser, 2, "entry#note");
    browser.send(note).await.unwrap();
    shows(&mut browser, "written").await;
    drop(browser);
    ready.stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    drop(held);

    // The batch that sent the request leaves the history.
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let head = store.read(|s| s.image_positions()).unwrap().batch;
    while trim_batch_log(&mut store, head).unwrap() < head {}
    store.park().unwrap();

    let serve = || async {
        let (ready, started) = tokio::sync::oneshot::channel();
        let options = launch::Options {
            base: dir.path().to_owned(),
            ..Default::default()
        };
        let task = tokio::spawn(launch::serve(
            dir.path().join("server.json"),
            options,
            Some(ready),
        ));
        (started.await.unwrap(), task)
    };
    if refused {
        REFUSED.lock().unwrap().insert(hash);
        let (ready, task) = serve().await;
        answer(asked(&service).await).await;
        let stored = async {
            let db = rusqlite::Connection::open(installed::path(dir.path(), 7)).unwrap();
            let sql = "SELECT count(*) FROM outbox_responses";
            while db.query_row(sql, [], |row| row.get::<_, u32>(0)).unwrap() == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(LIMIT, stored).await.expect("a stored answer");
        ready.stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        REFUSED.lock().unwrap().remove(&hash);
    }
    let (ready, task) = serve().await;
    let (mut browser, first) = socket::connect_view(ready.address, 7, hash, 1, false, ui).await;
    if !refused {
        assert!(has_text(&first.rows, "pending"));
        answer(asked(&service).await).await;
    }
    if !has_text(&first.rows, "Expired") {
        shows(&mut browser, "Expired").await;
    }
    let ask = click(&browser, 3, "entry#ask");
    browser.send(ask).await.unwrap();
    shows(&mut browser, "pending").await;
    answer(asked(&service).await).await;
    shows(&mut browser, "done").await;
    drop(browser);
    ready.stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

async fn signed_socket(addr: std::net::SocketAddr, signer: u8) -> socket::Socket {
    use commonfabric_core_abi::session::{ClientKind, Control, Open};
    use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_proof};
    use futures_util::{SinkExt, StreamExt};
    use socket::{Socket, key};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut socket = Socket {
        inner,
        instance: [0; 32],
    };
    let challenge = socket.next().await.unwrap().unwrap().into_data();
    let Control::Challenge {
        identity, nonce, ..
    } = Control::decode(&challenge).unwrap()
    else {
        panic!("Expected challenge");
    };
    assert_eq!(identity, key(99).did().as_str());
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [8; 16],
        keys: vec![],
        signing_key: key(signer).public_key().to_vec(),
        signature: open_proof(&key(signer), &nonce, &identity, &addr.to_string()).unwrap(),
        chain: vec![],
        scope: None,
        client: None,
    });
    socket
        .send(Message::Binary(open.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = socket.next().await.unwrap().unwrap().into_data();
    assert!(matches!(
        Control::decode(&reply).unwrap(),
        Control::Welcome { .. }
    ));
    socket
}

#[tokio::test]
async fn t_lang_26_owner_and_writer_receive_different_controls() {
    let source = COUNTER
        .replace("handler, pattern", "myRole, handler, pattern")
        .replace(
            "<span>{s.count}</span>",
            "<span>{myRole() === 'owner' ? 'Owner controls' : 'Writer'}</span>",
        );
    let app = Harness::install(compile(&source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "Owner controls");
    assert_eq!(app.view(1).one("span").text, "Writer");
    app.shutdown().await;
}

#[tokio::test]
async fn t_space_13_keyed_member_list_and_handler_use_the_browser_snapshot() {
    let source = COUNTER
        .replace("handler, pattern", "handler, members, pattern")
        .replace("s.count + 1", "members().length")
        .replace(
            "<span>{s.count}</span>",
            "<span>{s.count}</span>{members().map(member=><p>{member.role}</p>)}",
        );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    assert_eq!(
        app.view(1)
            .all("p")
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>(),
        ["owner", "writer"]
    );
    app.fire(1, click("Bump")).await;
    assert_eq!(app.view(0).one("span").text, "2");
    app.shutdown().await;
}

#[test]
fn t_space_13_ten_rooms_and_copy_to_an_outside_field() {
    use commonfabric_core_exec::{
        Datum,
        client::{self, BrowserPolicy, BrowserSession},
        eval::Evaluator,
        runtime::RunFault,
    };
    use commonfabric_core_ir::{
        identity::{Id, SpaceIdentity},
        plan::*,
    };
    use commonfabric_core_store::{
        binding::Store,
        events::PrincipalId,
        members::{Role, Subject},
    };
    let source = r#"import {handler,members,pattern,type Principal,type InstanceRef,type PatternState,type Default} from '@commonfabric/pattern-language';
        interface Room {}
        type Entry={role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
        type State={room:InstanceRef<Room>; copies:Default<Entry[],[]>};
        const copy=handler<void,State>((_,s)=>{
            for(const member of members(s.room)) s.copies.push({subject:member.subject,role:member.role});
        });
        export const Rooms=pattern((s:PatternState<State>)=>({count:members(s.room).length,copy:copy(s)}));"#;
    let plan = decode_executable(&compile(source).plan_bytes).unwrap();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let actor = PrincipalId([43; 32]);
    let principal = commonfabric_core_server::auth::did(&actor.0);
    let policy = BrowserPolicy {
        viewer_role: Some(Role::Writer),
        ..Default::default()
    };
    let (session, _) = policy
        .session(
            &BrowserSession {
                id: vec![],
                principal: principal.clone(),
            },
            0,
            &labels,
        )
        .unwrap();
    let identity = SpaceIdentity::new(&[50; 32]);
    let mut world =
        client::materialize(&policy, &plan, [], &mut labels, &Default::default()).unwrap();
    let public = labels.public();
    let handler = *plan.handlers.keys().next().unwrap();
    let viewer = labels
        .intern(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                principal.clone(),
            )]],
            integrity: vec![],
        })
        .unwrap();
    let mut rooms = vec![];
    for n in 1..=10u8 {
        let mut store = Store::open_in_memory().unwrap();
        store
            .set_member(Subject::Principal(PrincipalId([n; 32])), Some(Role::Owner))
            .unwrap();
        for extra in 1..n {
            store
                .set_member(
                    Subject::Principal(PrincipalId([100 + extra; 32])),
                    Some(Role::Sender),
                )
                .unwrap();
        }
        if n < 10 {
            store
                .set_member(
                    Subject::Principal(actor),
                    Some(if n == 9 { Role::Sender } else { Role::Reader }),
                )
                .unwrap();
        }
        let id = Id::from_bytes([n; 32]);
        store.prepare_instances().unwrap();
        store
            .write(|w| {
                w.create_instance(
                    commonfabric_core_store::instances::Instance {
                        id,
                        plan: PlanHash([5; 32]),
                        lineage: LineageId([4; 32]),
                        owner: None,
                    },
                    &Default::default(),
                )
            })
            .unwrap();
        let space =
            commonfabric_core_store::two_commit::Space::open([n; 32], store, 32, |_| Ok(()))
                .unwrap();
        let projection = world.project_instance_members(&space, id, &principal, &mut labels);
        assert_eq!(projection.is_ok(), n < 9, "room {n}: {projection:?}");
        let room = Datum::new(Value::Reference(Reference::Handle(id)), public.clone());
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        rooms.push(commonfabric_core_exec::eval::OutputRow {
            id,
            record: if n == 1 {
                Datum::new(Value::Reference(Reference::Handle(id)), viewer.clone())
            } else {
                room.clone()
            },
            order: commonfabric_core_exec::runtime::QueryOrder::Ordinal(n as u64).into(),
        });
        let args = vec![
            Datum::new(Value::Record(Default::default()), public.clone()),
            room,
        ];
        let run = eval
            .trace_handler(handler, args, 1, &mut labels, 100000)
            .unwrap();
        assert!(run.changes.is_empty());
        let fault = run.result.unwrap_err().fault;
        if n < 9 {
            assert!(matches!(fault, RunFault::WriteRefused(_)), "{fault:?}");
        } else {
            assert_eq!(fault, RunFault::ReadRefused);
        }
    }
    // A collection read observes the labels of all its rows. Isolate each
    // handle to check the audience of the role independently of the others.
    let roles = compile(
        r#"import {myRole,pattern,type Members,type PatternState} from '@commonfabric/pattern-language';
        interface Room {}
        export const Rooms=pattern((s:PatternState<{rooms:Members<Room>}>)=>({
            roles:s.rooms.map(room=>({role:myRole(room)}))
        }));"#,
    );
    let role_plan = decode_executable(&roles.plan_bytes).unwrap();
    let verified = commonfabric_core_verify::verify_plan(&role_plan).unwrap();
    let input = *role_plan.inputs.keys().next().unwrap();
    let query = role_plan.views.values().next().unwrap().query;
    for (i, room) in rooms.iter().enumerate() {
        let bindings = [(input, vec![room.clone()])].into();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let result = eval
            .query(query, &[], &mut labels, 100000, &mut Default::default())
            .unwrap();
        let roles = result.rows[0].fields().unwrap().values().next().unwrap();
        let Value::Array(items) = &*roles.value else {
            panic!("{roles:?}")
        };
        let Value::Record(fields) = &*items[0].value else {
            panic!("{items:?}")
        };
        let role = &fields[&0];
        let expected = if let Some((_, members)) = world.instance_members.get(&room.id) {
            assert_eq!(*role.value, Value::Enum(1));
            labels.join_ids(&room.record.label, &members.label).unwrap()
        } else if i == 8 {
            assert_eq!(*role.value, Value::Enum(2));
            viewer.clone()
        } else {
            assert_eq!(*role.value, Value::Reason(UnavailableReason::Refused));
            viewer.clone()
        };
        assert!(
            labels.equivalent_ids(&role.label, &expected).unwrap(),
            "room {i}: {:?} expected {:?}",
            labels.resolve(&role.label),
            labels.resolve(&expected)
        );
        assert!(!labels.can_write_ids(&role.label, &public).unwrap());
    }
    let source = r#"import {members,pattern,type Members,type PatternState} from '@commonfabric/pattern-language';
        interface Room {}
        export const Rooms=pattern((s:PatternState<{rooms:Members<Room>}>)=>({
            counts:s.rooms.map(room=>({count:members(room).length}))
        }));"#;
    let bundle = compile(source);
    let list = decode_executable(&bundle.plan_bytes).unwrap();
    let verified = commonfabric_core_verify::verify_plan(&list).unwrap();
    let input = *list.inputs.keys().next().unwrap();
    let query = list.views.values().next().unwrap().query;
    let bindings = [(input, rooms)].into();
    let authority = Default::default();
    let eval = Evaluator::new(
        &verified, &world, &session, &identity, &bindings, &authority,
    );
    let result = eval
        .query(query, &[], &mut labels, 100000, &mut Default::default())
        .unwrap();
    let counts = result.rows[0].fields().unwrap().values().next().unwrap();
    let Value::Array(items) = &*counts.value else {
        panic!("{counts:?}");
    };
    assert_eq!(items.len(), 10);
    for (i, item) in items.iter().enumerate() {
        let Value::Record(fields) = &*item.value else {
            panic!("{item:?}");
        };
        let count = fields.values().next().unwrap();
        assert_eq!(
            *count.value,
            if i < 8 {
                Value::Number(Number::new((i + 2) as f64))
            } else {
                Value::Reason(UnavailableReason::Refused)
            }
        );
    }
}

#[test]
fn participant_input_relabels_the_same_compiled_instance_after_committed_edits() {
    use commonfabric_core_exec::{Datum, client::BrowserSession};
    use commonfabric_core_ir::identity::{Id, SpaceIdentity};
    use commonfabric_core_server::exec_core::composition::{Declaration, State};

    let compiled = compile(
        r#"
import {handler, pattern, type PatternState, type Confidential, type Principal, type UserRole} from "@commonfabric/pattern-language";
type State = {
  participants: Principal[];
  content: Confidential<string, readonly [UserRole<"participants">]>;
};
const replace = handler<{ members: Principal[] }, State>((e, s) => { s.participants = e.members; });
export const App = pattern((s: PatternState<State>) => ({ content: s.content, replace: replace(s) }));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let decl = Declaration {
        plan: commonfabric_core_verify::verify_plan(&plan).unwrap(),
        lock: &compiled.updated_lock,
        name: &compiled.root,
    };
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let roster = |names: &[&str]| {
        Datum::new(
            Value::Array(
                names
                    .iter()
                    .map(|name| Datum::new(Value::Principal((*name).into()), public.clone()))
                    .collect(),
            ),
            public.clone(),
        )
    };
    let content = decl.input("content").unwrap();
    let inputs = [
        (decl.input("participants").unwrap(), roster(&["ada", "bea"])),
        (
            content,
            Datum::new(Value::Text("private".into()), public.clone()),
        ),
    ]
    .into();
    let mut state = State::new(&decl, Id::from_bytes([1; 32]), inputs, &labels).unwrap();
    let identity = SpaceIdentity::new(&[50; 32]);
    let actor = |name: &str| BrowserSession {
        principal: name.into(),
        id: vec![1],
    };
    let verb = plan.interface.verbs.values().next().unwrap();
    let commonfabric_core_ir::plan::TypeDef::Row { fields } =
        &plan.types[verb.argument_row_type.0 as usize]
    else {
        panic!("Expected a roster event");
    };
    let members = fields.keys().next().unwrap().0;
    for (revision, names) in [&["ada", "bea"][..], &["ada", "bea", "cy"], &["ada", "cy"]]
        .into_iter()
        .enumerate()
    {
        if revision > 0 {
            let frame = state
                .snapshot(&decl, &actor("ada"), 0, Default::default(), &mut labels)
                .unwrap();
            let run = frame
                .run(
                    &decl,
                    &identity,
                    &mut labels,
                    verb.handler,
                    Datum::new(
                        Value::Record([(members, roster(names))].into()),
                        public.clone(),
                    ),
                    revision as u64,
                )
                .unwrap();
            state.commit(&decl, frame, &run).unwrap();
        }
        for viewer in ["ada", "bea", "cy", "dee"] {
            let frame = state
                .snapshot(&decl, &actor(viewer), 0, Default::default(), &mut labels)
                .unwrap();
            let result = frame.read_view(
                &decl,
                &identity,
                &mut labels,
                decl.output("content").unwrap(),
                &mut Default::default(),
            );
            assert_eq!(
                result.is_ok(),
                names.contains(&viewer),
                "{viewer} at {revision}"
            );
            if let Ok(output) = result {
                assert_eq!(output.rows.len(), 1);
                let value = output.rows[0].fields().unwrap().values().next().unwrap();
                assert_eq!(*value.value, Value::Text("private".into()));
                assert!(
                    labels
                        .can_access_id(frame.session.clearance(), &value.label)
                        .unwrap()
                );
            }
        }
    }
}

#[tokio::test]
async fn projected_only_root_renders_plain_child_sub_plan() {
    let source = r#"
import { pattern, TITLE, UI, type Default, type PatternState, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

const Child = pattern((s: PatternState<{ label: string }>) => ({
  [UI]: <span>{s.label}</span>,
}));

interface State {
  title: PerSpace<Default<string, "M1 Tracker">>;
  note: PerUser<Default<string, "private">>;
}

export default pattern((s: PatternState<State>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: <div><Child label={s.title} /></div>,
}));
"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    assert_eq!(app.view(0).one("span").text, "M1 Tracker");
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "M1 Tracker");
}

#[tokio::test]
async fn projected_only_root_renders_and_reloads_stateful_child_sub_plan() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

interface ChildInput {
  text: string;
  open: PerUser<Default<boolean, false>>;
}

const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const StatefulChild = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  items: PerSpace<Default<{ text: string }[], []>>;
}

const seed = handler<void, Pick<State, "items">>((_, s) => {
  s.items.push({ text: "hello" });
});

export default pattern((s: PatternState<State>) => {
  const add = seed(s);
  return {
    [TITLE]: s.title,
    seed: add,
    [UI]: (
      <div>
        <button type="button" onClick={add}>Add</button>
        {s.items.map((item) => <StatefulChild text={item.text} />)}
      </div>
    ),
  };
});
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(
        matches!(added.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        added.outcome
    );
    assert_eq!(app.view(0).one("span").text, "hello:closed");
    assert_eq!(app.view(1).one("span").text, "hello:closed");
    app.reload(0).await;
    app.reload(1).await;
    assert_eq!(app.view(0).one("span").text, "hello:closed");
    assert_eq!(app.view(1).one("span").text, "hello:closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_mixes_withheld_stateless_child_and_stateful_sibling_child() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

interface Row {
  text: string;
  hidden: string;
}

const Plain = pattern((s: PatternState<{ labels: Row[] }>) => ({
  [UI]: (
    <section>
      <p>count:{s.labels.length}</p>
      <ul>{s.labels.map((item) => <li>{item.text}</li>)}</ul>
    </section>
  ),
}));

interface ChildInput {
  text: string;
  open: PerUser<Default<boolean, false>>;
}

const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const StatefulChild = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  note: PerUser<Default<string, "secret-note">>;
  secret: PerSpace<Default<string, "raw-secret">>;
  items: PerSpace<Default<Row[], []>>;
}

const seed = handler<void, Pick<State, "items">>((_, s) => {
  s.items.push({ text: "hello", hidden: "internal-only" });
});

export default pattern((s: PatternState<State>) => {
  const add = seed(s);
  return {
    [TITLE]: s.title,
    note: s.note,
    secret: s.secret,
    seed: add,
    [UI]: (
      <div>
        <button type="button" onClick={add}>Add</button>
        <Plain labels={s.items} />
        {s.items.map((item) => <StatefulChild text={item.text} />)}
      </div>
    ),
  };
});
"#;
    let compiled = compile(source);
    let hash = commonfabric_core_ir::plan::PlanHash(compiled.plan_hash);
    let ui = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let mut app = Harness::install(compiled, &[1, 2]).await;

    // Initial empty list renders the server-projected stateless child cleanly.
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "count:0");
        assert_eq!(app.view(viewer).all("li").count(), 0);
        assert_eq!(app.view(viewer).all("span").count(), 0);
    }

    // Populating the list renders both the server-projected stateless child and
    // the browser-composed stateful sibling child for both viewers.
    let added = app.fire(0, click("Add")).await;
    assert!(
        matches!(added.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        added.outcome
    );
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "count:1");
        assert_eq!(app.view(viewer).one("li").text, "hello");
        assert_eq!(app.view(viewer).one("span").text, "hello:closed");
    }

    // Reloading both viewers preserves both child views.
    app.reload(0).await;
    app.reload(1).await;
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "count:1");
        assert_eq!(app.view(viewer).one("li").text, "hello");
        assert_eq!(app.view(viewer).one("span").text, "hello:closed");
    }

    // Verify raw singleton and collection rows stay withheld on the wire.
    let (_socket, first) = socket::connect_view(app.addr, 7, hash, 1, false, ui).await;
    assert!(!has_text(&first.rows, "secret-note"));
    assert!(!has_text(&first.rows, "raw-secret"));
    assert!(!has_text(&first.rows, "internal-only"));

    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_routes_events_for_projected_and_local_sibling_children() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSession, type PerSpace, type PerUser, type Verb } from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

const Plain = pattern((s: PatternState<{ labels: Row[]; onAdd: Verb<{ text: string }> }>) => ({
  [UI]: (
    <section>
      <p>count:{s.labels.length}</p>
      <button type="button" onClick={() => s.onAdd({ text: "hello" })}>AddFromPlain</button>
    </section>
  ),
}));

interface ChildInput {
  text: string;
  open: PerSession<Default<boolean, false>>;
}

const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const SessionChild = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}

const seed = handler<{ text: string }, Pick<State, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<State>) => {
  const add = seed(s);
  return {
    [TITLE]: s.title,
    note: s.note,
    seed: add,
    [UI]: (
      <div>
        <Plain labels={s.items} onAdd={add} />
        {s.items.map((item) => <SessionChild text={item.text} />)}
      </div>
    ),
  };
});
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("p").text, "count:0");
    // Event originating inside the server-projected stateless child routes via `window_ids`.
    let added = app.fire(0, click("AddFromPlain")).await;
    assert!(
        matches!(added.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        added.outcome
    );
    assert_eq!(app.view(0).one("p").text, "count:1");
    assert_eq!(app.view(1).one("p").text, "count:1");
    assert_eq!(app.view(0).one("span").text, "hello:closed");
    assert_eq!(app.view(1).one("span").text, "hello:closed");

    // Event originating inside the browser-composed stateful sibling routes via `ids`.
    let toggled = app.fire(0, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "hello:open");
    assert_eq!(app.view(1).one("span").text, "hello:closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_projects_stateless_wrapper_with_stateful_grandchild() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSession, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

interface Row {
  text: string;
  hidden: string;
}

interface GrandchildInput {
  text: string;
  open: PerSession<Default<boolean, false>>;
}

const toggle = handler<void, Pick<GrandchildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const StatefulGrandchild = pattern((s: PatternState<GrandchildInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

const Wrapper = pattern((s: PatternState<{ items: Row[] }>) => ({
  [UI]: (
    <section>
      <p>wrapped:{s.items.length}</p>
      {s.items.map((item) => <StatefulGrandchild text={item.text} />)}
    </section>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  note: PerUser<Default<string, "secret-note">>;
  items: PerSpace<Default<Row[], []>>;
}

const seed = handler<void, Pick<State, "items">>((_, s) => {
  s.items.push({ text: "hello", hidden: "internal-only" });
});

export default pattern((s: PatternState<State>) => {
  const add = seed(s);
  return {
    [TITLE]: s.title,
    note: s.note,
    seed: add,
    [UI]: (
      <div>
        <button type="button" onClick={add}>Add</button>
        <Wrapper items={s.items} />
      </div>
    ),
  };
});
"#;
    let compiled = compile(source);
    let hash = commonfabric_core_ir::plan::PlanHash(compiled.plan_hash);
    let ui = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
    let mut app = Harness::install(compiled, &[1, 2]).await;

    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "wrapped:0");
        assert_eq!(app.view(viewer).all("span").count(), 0);
    }

    let added = app.fire(0, click("Add")).await;
    assert!(
        matches!(added.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        added.outcome
    );
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "wrapped:1");
        assert_eq!(app.view(viewer).one("span").text, "hello:closed");
    }

    // Clicking Toggle inside the stateful grandchild hosted by the projected
    // wrapper updates only viewer 0's session state.
    let toggled = app.fire(0, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "hello:open");
    assert_eq!(app.view(1).one("span").text, "hello:closed");

    app.reload(0).await;
    app.reload(1).await;
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "wrapped:1");
        assert_eq!(app.view(viewer).one("span").text, "hello:closed");
    }

    let (_socket, first) = socket::connect_view(app.addr, 7, hash, 1, false, ui).await;
    assert!(!has_text(&first.rows, "secret-note"));
    assert!(!has_text(&first.rows, "internal-only"));

    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_switches_region_between_local_and_projected_children() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSession, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

const Plain = pattern((s: PatternState<{ labels: Row[] }>) => ({
  [UI]: <p>projected:{s.labels.length}</p>,
}));

interface ChildInput {
  text: string;
  open: PerSession<Default<boolean, false>>;
}

const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const StatefulChild = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  note: PerUser<Default<string, "private">>;
  showLocal: PerSpace<Default<boolean, true>>;
  items: PerSpace<Default<Row[], []>>;
}

const flip = handler<void, Pick<State, "showLocal">>((_, s) => {
  s.showLocal = !s.showLocal;
});

const seed = handler<void, Pick<State, "items">>((_, s) => {
  s.items.push({ text: "hello" });
});

export default pattern((s: PatternState<State>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <div>
      <button type="button" onClick={flip(s)}>Flip</button>
      <button type="button" onClick={seed(s)}>Add</button>
      {s.showLocal ? <StatefulChild text="local" /> : <Plain labels={s.items} />}
    </div>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "local:closed");
    assert_eq!(app.view(0).all("p").count(), 0);

    // Mutate local state, then switch the region from local child to projected sibling.
    app.fire(0, click("Toggle")).await;
    assert_eq!(app.view(0).one("span").text, "local:open");

    let to_projected = app.fire(0, click("Flip")).await;
    assert!(matches!(
        to_projected.outcome,
        Some(Outcome::Committed { .. })
    ));
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).all("span").count(), 0);
        assert_eq!(app.view(viewer).one("p").text, "projected:0");
    }

    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "projected:1");
    }

    // Switch back from projected sibling to local child cleanly.
    let to_local = app.fire(0, click("Flip")).await;
    assert!(matches!(to_local.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).all("p").count(), 0);
    assert_eq!(app.view(0).one("span").text, "local:open");
    assert_eq!(app.view(1).one("span").text, "local:closed");

    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "local:closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_composes_stateless_helper_inside_local_stateful_child() {
    let source = r#"
import { handler, pattern, TITLE, UI, type Default, type PatternState, type PerSession, type PerSpace, type PerUser } from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

const Plain = pattern((s: PatternState<{ labels: Row[] }>) => ({
  [UI]: <p>count:{s.labels.length}</p>,
}));

const Badge = pattern((s: PatternState<{ text: string; open: boolean }>) => ({
  [UI]: <em>{s.text}:{s.open ? "open" : "closed"}</em>,
}));

interface ChildInput {
  text: string;
  open: PerSession<Default<boolean, false>>;
}

const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});

const StatefulParent = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <Badge text={s.text} open={s.open} />
      <button type="button" onClick={toggle(s)}>Toggle</button>
    </div>
  ),
}));

interface State {
  title: PerSpace<Default<string, "Room">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}

const seed = handler<void, Pick<State, "items">>((_, s) => {
  s.items.push({ text: "hello" });
});

export default pattern((s: PatternState<State>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <div>
      <button type="button" onClick={seed(s)}>Add</button>
      <Plain labels={s.items} />
      {s.items.map((item) => <StatefulParent text={item.text} />)}
    </div>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("p").text, "count:0");
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "count:1");
        assert_eq!(app.view(viewer).one("em").text, "hello:closed");
    }
    let toggled = app.fire(0, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(0).one("em").text, "hello:open");
    assert_eq!(app.view(1).one("em").text, "hello:closed");
    app.reload(0).await;
    assert_eq!(app.view(0).one("em").text, "hello:closed");
    app.shutdown().await;
}

/// A page where a member writes a letter to a person that the page lists.
const LETTERS: &str = r#"
import {
  handler, pattern, UI, type Confidential, type Default, type InstanceRef, type PatternState,
  type Principal, type UserRole,
} from "@commonfabric/pattern-language";
interface Shown { title: string }
interface LetterState {
  readers: Principal[];
  title: Default<string, "Letter">;
  text: Confidential<string, readonly [UserRole<"readers">]>;
}
export const Letter = pattern<LetterState, Shown>((s: PatternState<LetterState>) => ({
  title: s.title, [UI]: <em>{s.text}</em>
}));
interface State {
  people: Default<{ person: Principal }[], []>;
  letters: Default<{ letter: InstanceRef<Shown> }[], []>;
}
const join = handler<void, Pick<State, "people">>((_, s, { issuer }) => {
  s.people.push({ person: issuer });
});
const write = handler<{ person: Principal }, Pick<State, "letters">>(({ person }, s) => {
  const letter: InstanceRef<Shown> = Letter({ readers: [person], text: "Hello" });
  s.letters.push({ letter });
});
export default pattern((s: PatternState<State>) => {
  const send = write(s);
  return { [UI]: <div>
    <button type="button" onClick={join(s)}>Join</button>
    {s.people.map((row) =>
      <button type="button" onClick={() => send({ person: row.person })}>Write</button>)}
    <i>{s.letters.length}</i>
  </div> };
});
"#;

/// Serves the pattern to two members. The page lists the first.
async fn letters(source: &str) -> Harness {
    let compiled = compile(source);
    let lock = compiled.updated_lock.clone();
    let app = Harness::install(compiled, &[1, 2]).await;
    // Creating an instance needs the saved source of the pattern it links. The
    // server starts again so that the views open after the save.
    socket::save_pattern(app.addr, installed::id(7), &lock, 1, source).await;
    let mut app = app.restart(compile(source), &[1, 2]).await;
    let joined = app.fire(0, click("Join")).await;
    assert!(matches!(joined.outcome, Some(Outcome::Committed { .. })));
    app
}

// The name says who chose it, and everyone may read it. So it can say who reads
// the new instance.
#[tokio::test]
async fn a_person_chosen_in_a_page_can_be_the_reader_of_a_new_instance() {
    let source = LETTERS
        .replace("readers: Principal[];", "reader: Principal;")
        .replace("UserRole<\"readers\">", "UserRole<\"reader\">")
        .replace("readers: [person]", "reader: person");
    assert!(!source.contains("readers"));
    let mut app = letters(&source).await;
    let written = app.fire(1, click("Write")).await;
    assert!(
        matches!(written.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        written.outcome
    );
    assert_eq!(app.view(1).one("i").text, "1");
    // A server reads the name from its store when it starts.
    let mut app = app.restart(compile(&source), &[1, 2]).await;
    let written = app.fire(1, click("Write")).await;
    assert!(matches!(written.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(1).one("i").text, "2");
    app.shutdown().await;
}

// An instance whose text nobody may read cannot be created. The event is
// refused, and the space stays open.
#[tokio::test]
async fn a_creation_that_names_no_reader_is_refused() {
    let source = LETTERS.replace("readers: [person]", "readers: []");
    assert_ne!(source, LETTERS);
    let mut app = letters(&source).await;
    for _ in 0..2 {
        let written = app.fire(1, click("Write")).await;
        assert!(
            matches!(&written.outcome, Some(Outcome::Refused { reason })
                if reason.class() == ReasonClass::Invalid),
            "{:?}",
            written.outcome
        );
    }
    let joined = app.fire(1, click("Join")).await;
    assert!(matches!(joined.outcome, Some(Outcome::Committed { .. })));
    app.reload(1).await;
    assert_eq!(app.view(1).one("i").text, "0");
    app.shutdown().await;
}

const SELECTION: &str = r#"
import { handler, pattern, UI, type Default, type PatternState, type PerSession, type PerSpace } from "@commonfabric/pattern-language";
interface Row { name: string; why?: string }
interface State {
  rows: PerSpace<Default<Row[], []>>;
  chosen?: PerSession<Row>;
  count?: PerSession<number>;
}
const add = handler<void, Pick<State, "rows">>((_, s) => {
  s.rows.push({ name: "spring", why: "" });
});
const listed = handler<{ row: Row }, Pick<State, "rows" | "chosen">>(({ row }, s) => {
  if (s.rows.includes(row)) s.chosen = row;
});
const found = handler<{ name: string }, Pick<State, "rows" | "chosen">>(({ name }, s) => {
  s.chosen = s.rows.find((row) => row.name === name);
});
const counted = handler<void, Pick<State, "rows" | "count">>((_, s) => {
  s.count = s.rows.length;
});
const write = handler<void, Pick<State, "rows" | "chosen">>((_, s) => {
  const row = s.chosen;
  if (row === undefined) s.rows.push({ name: "nothing chosen" });
  else row.why = "written";
});
const report = handler<void, Pick<State, "rows" | "count">>((_, s) => {
  s.rows.push({ name: s.count === undefined ? "no count" : `count ${s.count}` });
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={add(s)}>Add</button>
    <button onClick={counted(s)}>Count</button>
    <button onClick={write(s)}>Write</button>
    <button onClick={report(s)}>Report</button>
    {s.rows.map((row) => <div>
      <p>{row.name}: {row.why}{s.chosen === row ? "*" : ""}</p>
      <button onClick={() => listed(s)({ row })}>Listed</button>
      <button onClick={() => found(s)({ name: row.name })}>Found</button>
    </div>)}
  </div>,
}));
"#;

/// CLIENT-54: the browser does not hold the list that these handlers read, so
/// the value of the tab comes from the run on the server.
#[tokio::test]
async fn a_tab_value_that_depends_on_stored_rows_reaches_the_next_handler() {
    let mut app = Harness::install(compile(SELECTION), &[1, 2]).await;
    let rows = |view: &View| view.all("p").map(|p| p.text.clone()).collect::<Vec<_>>();
    app.fire(0, click("Add")).await;
    for choose in ["Listed", "Found"] {
        let chosen = app.fire(0, click(choose)).await;
        assert!(matches!(chosen.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(rows(app.view(0)), ["spring: *"], "{choose}");
        assert_eq!(rows(app.view(1)), ["spring: "], "{choose}");
        let written = app.fire(0, click("Write")).await;
        assert!(matches!(written.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(rows(app.view(0)), ["spring: written*"], "{choose}");
        app.shutdown().await;
        app = Harness::install(compile(SELECTION), &[1, 2]).await;
        app.fire(0, click("Add")).await;
    }
    app.fire(0, click("Count")).await;
    // Each tab has its own value.
    for viewer in 0..2 {
        app.fire(viewer, click("Report")).await;
    }
    assert_eq!(rows(app.view(0)), ["spring: ", "count 1: ", "no count: "]);
    app.shutdown().await;
}

/// The server also sends the identity of a row that the page does not show, so
/// that the tab may name it in the next event.
#[tokio::test]
async fn a_handler_can_choose_a_row_that_the_page_does_not_show() {
    let source = SELECTION
        .replace(
            "{s.rows.map((row)",
            r#"{s.rows.filter((row) => row.why === "written").map((row)"#,
        )
        .replace(
            "<button onClick={report(s)}>",
            r#"<button onClick={() => found(s)({ name: "spring" })}>Pick</button>
    <button onClick={report(s)}>"#,
        );
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Add")).await;
    let picked = app.fire(0, click("Pick")).await;
    assert!(matches!(picked.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).all("p").count(), 0);
    let written = app.fire(0, click("Write")).await;
    assert!(matches!(written.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "spring: written*");
    app.shutdown().await;
}

const COPIED_DRAFT: &str = r#"
import { handler, pattern, UI, type Default, type PatternState, type PerSession } from "@commonfabric/pattern-language";
interface State {
  saved: Default<string, "">;
  draft: PerSession<Default<string, "">>;
  open: PerSession<Default<boolean, false>>;
}
const start = handler<void, State>((_, s) => {
  s.open = true;
  s.draft = s.saved;
});
const edit = handler<{ detail: { value: string } }, Pick<State, "draft" | "open">>(({ detail }, s) => {
  if (!s.open) throw new Error("Start first.");
  s.draft = detail.value;
});
const save = handler<void, State>((_, s) => {
  s.saved = s.draft;
  if (s.open) {
    s.open = false;
    s.draft = "";
  }
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={start(s)}>Start</button>
    <cf-input value={s.draft} oncf-input={edit(s)} />
    <button onClick={save(s)}>Save</button>
  </div>,
}));
"#;

/// CLIENT-54: a browser that held the saved text could predict these handlers.
/// The page does not show it, so the values of the tab come from the server.
#[tokio::test]
async fn a_tab_value_that_the_browser_failed_to_predict_reaches_the_next_handler() {
    // The engine delivers the first page. The directory delivers the second,
    // which can show an answer.
    let answers = COPIED_DRAFT
        .replace("import { handler,", "import { generateText, handler,")
        .replace(
            "  </div>",
            r#"    <b>{generateText({ prompt: "" }).result ?? "idle"}</b>
  </div>"#,
        );
    assert_ne!(answers, COPIED_DRAFT);
    // The third page lists two instances, and one of them is the draft.
    let (_, draft) = COPIED_DRAFT.split_once("interface State").unwrap();
    let (state, view) = draft.split_once("export default pattern(").unwrap();
    let view = view.replacen("({", "({ title: \"Note\", toggle: save(s),", 1);
    let (before, rest) = MEMBERS.split_once("export const Note").unwrap();
    let (_, after) = rest.split_once("export const Poll").unwrap();
    let before = before.replace("type PerUser,", "type PerUser, type PerSession,");
    let listed = format!(
        "{before}interface State{state}export const Note = pattern({view}export const Poll{after}"
    );
    let apps = [
        Harness::install(compile(COPIED_DRAFT), &[1]).await,
        Harness::install(compile(&answers), &[1]).await,
        Harness::members(compile(&listed), &[1, 2], None).await,
    ];
    for mut app in apps {
        let mut saved = "";
        for text in ["Bread", "Rolls"] {
            let started = app.fire(0, click("Start")).await;
            assert!(matches!(started.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(0).one("cf-input").value, saved);
            app.fire(0, edit(text)).await;
            assert!(!app.view(0).refused, "{text}");
            let stored = app.fire(0, click("Save")).await;
            assert!(matches!(stored.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(0).one("cf-input").value, "", "{text}");
            saved = text;
        }
        app.fire(0, click("Start")).await;
        assert_eq!(app.view(0).one("cf-input").value, saved);
        app.shutdown().await;
    }
}

/// CLIENT-54: an answer to an earlier event does not replace what the person
/// typed while it was on its way.
#[tokio::test]
async fn a_returned_tab_value_preserves_newer_typing() {
    let source = COPIED_DRAFT.replace("if (!s.open) throw new Error(\"Start first.\");", "");
    assert_ne!(source, COPIED_DRAFT);
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, edit("Bread")).await;
    app.fire(0, click("Save")).await;
    let start = app.submit(0, click("Start"));
    app.fire(0, edit("Rolls")).await;
    let started = app.settle(start).await;
    assert!(matches!(started.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("cf-input").value, "Rolls");
    app.fire(0, click("Save")).await;
    app.fire(0, click("Start")).await;
    assert_eq!(app.view(0).one("cf-input").value, "Rolls");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_shows_fallback_only_for_unavailable_member_beside_projected_and_local_children()
 {
    let source = r#"
import { handler, pattern, TITLE, UI, type PatternState, type Default, type InstanceRef, type Members, type PerSession, type PerSpace, type PerUser, type Verb } from "@commonfabric/pattern-language";

interface Pin { pinned: Default<boolean, false> }
const togglePin = handler<void, Pin>((_, s) => { s.pinned = !s.pinned; });
export const Note = pattern((s: PatternState<Pin>) => ({
  title: "Note", toggle: togglePin(s), [UI]: <strong>{s.pinned ? "Pinned" : "Note"}</strong>
}));
export const Poll = pattern((s: PatternState<Pin>) => ({
  title: "Poll", toggle: togglePin(s), [UI]: <strong>{s.pinned ? "Pinned" : "Poll"}</strong>
}));

interface Card { title: string; toggle: Verb<void> }
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({
  [UI]: <div>{s.item}</div>
}));
export const Gallery = pattern((s: PatternState<Pin>) => {
  const note = Note({});
  const poll = Poll({});
  return { [UI]: <div><Adapter item={note} /><Adapter item={poll} /></div> };
});
interface Row { name: string }

const Plain = pattern((s: PatternState<{ cards: Row[] }>) => ({
  [UI]: <p>cards:{s.cards.length}</p>,
}));

interface LocalInput {
  label: string;
  open: PerSession<Default<boolean, false>>;
}
const flipLocal = handler<void, Pick<LocalInput, "open">>((_, s) => {
  s.open = !s.open;
});
const StatefulChild = pattern((s: PatternState<LocalInput>) => ({
  [UI]: (
    <aside>
      <span>{s.label}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={flipLocal(s)}>Toggle</button>
    </aside>
  ),
}));

interface Reader {
  title: PerSpace<Default<string, "Board">>;
  items: Members<Card>;
  cards: PerSpace<Default<Row[], []>>;
  note: PerUser<Default<string, "private">>;
}

const addCard = handler<void, Pick<Reader, "cards">>((_, s) => {
  s.cards.push({ name: "first" });
});

export default pattern((s: PatternState<Reader>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <div>
      <nav>{s.items.map((item) => <article>{item}</article>)}</nav>
      <button type="button" onClick={addCard(s)}>Add</button>
      <Plain cards={s.cards} />
      <StatefulChild label="local" />
    </div>
  ),
}));
"#;
    let mut app = Harness::members(compile(source), &[1, 2], Some(1)).await;
    fn articles(view: &View) -> Vec<&str> {
        view.all("article")
            .map(|a| a.text.as_str())
            .collect::<Vec<_>>()
    }

    // Viewer 0 can read both members; viewer 1 sees the fallback only in the
    // unavailable member's slot while Poll, Plain, and StatefulChild render.
    assert_eq!(articles(app.view(0)), ["Note", "Poll"]);
    assert_eq!(
        articles(app.view(1)),
        ["This item is not available.", "Poll"]
    );
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "cards:2");
        assert_eq!(app.view(viewer).one("span").text, "local:closed");
    }

    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "cards:3");
    }
    assert_eq!(
        articles(app.view(1)),
        ["This item is not available.", "Poll"]
    );

    // The stateful local sibling stays interactive alongside the fallback.
    let toggled = app.fire(1, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(1).one("span").text, "local:open");
    assert_eq!(app.view(0).one("span").text, "local:closed");
    assert_eq!(
        articles(app.view(1)),
        ["This item is not available.", "Poll"]
    );
    assert_eq!(app.view(1).one("p").text, "cards:3");

    app.reload(1).await;
    assert_eq!(
        articles(app.view(1)),
        ["This item is not available.", "Poll"]
    );
    assert_eq!(app.view(1).one("p").text, "cards:3");
    assert_eq!(app.view(1).one("span").text, "local:closed");
    app.shutdown().await;
}

#[tokio::test]
async fn child_verb_with_defaulted_input_invokes_parent_handler_bound_and_omitted() {
    for (binding, expected_button) in [(r#" caption="OpenNow""#, "OpenNow"), ("", "Open")] {
        let source = format!(
            r#"
import {{
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
  type Verb,
}} from "@commonfabric/pattern-language";

type Change = {{ stepId: string; status: "open" | "done"; note?: string }};
type State = {{ message: Default<string, ""> }};

const change = handler<Change, State>(({{ stepId, status, note }}, s) => {{
  s.message = stepId + " " + status + " " + (note ?? "none");
}});

export const Controls = pattern(
  (s: PatternState<{{ set: Verb<Change>; caption: Default<string, "Open"> }}>) => ({{
    [UI]: (
      <div>
        <button
          type="button"
          onClick={{() => s.set({{ stepId: "s1", status: "open" }})}}
        >
          {{s.caption}}
        </button>
        <button
          type="button"
          onClick={{() => s.set({{ stepId: "s2", status: "done", note: "ok" }})}}
        >
          Done
        </button>
      </div>
    ),
  }}),
);

export default pattern((s: PatternState<State>) => ({{
  [UI]: (
    <section>
      <Controls set={{change(s)}}{binding} />
      <p>{{s.message}}</p>
    </section>
  ),
}}));
"#
        );
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        assert!(!app.view(0).refused);
        assert_eq!(app.view(0).one("p").text, "");
        let open = app.fire(0, click(expected_button)).await;
        assert!(matches!(open.outcome, Some(Outcome::Committed { .. })));
        for viewer in [0, 1] {
            assert_eq!(app.view(viewer).one("p").text, "s1 open none");
        }
        let done = app.fire(1, click("Done")).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
        for viewer in [0, 1] {
            assert_eq!(app.view(viewer).one("p").text, "s2 done ok");
        }
        app.reload(0).await;
        assert_eq!(app.view(0).one("p").text, "s2 done ok");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn projected_only_root_isolates_local_child_state_across_mapped_projected_wrapper_rows() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Item {
  text: string;
}

const Plain = pattern((s: PatternState<{ items: Item[]; add: Verb<{ kind: string }> }>) => ({
  [UI]: (
    <header>
      <p>count:{s.items.length}</p>
      <button type="button" onClick={() => s.add({ kind: "next" })}>Add</button>
    </header>
  ),
}));

interface SessionInput {
  text: string;
  open: PerSession<Default<boolean, false>>;
}
const flip = handler<void, Pick<SessionInput, "open">>((_, s) => {
  s.open = !s.open;
});
const SessionChild = pattern((s: PatternState<SessionInput>) => ({
  [UI]: (
    <div>
      <span>{s.text}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={flip(s)}>Toggle {s.text}</button>
    </div>
  ),
}));

const Wrapper = pattern((s: PatternState<{ text: string }>) => ({
  [UI]: (
    <section>
      <SessionChild text={s.text} />
    </section>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Item[], []>>;
}

const addItem = handler<{ kind: string }, Pick<Root, "items">>((_, s) => {
  const next = s.items.length === 0 ? "first" : "second";
  s.items.push({ text: next });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Plain items={s.items} add={addItem(s)} />
      {s.items.map((item) => <Wrapper text={item.text} />)}
    </main>
  ),
}));
"#;
    fn states(view: &View) -> Vec<&str> {
        view.all("span").map(|s| s.text.as_str()).collect()
    }

    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("p").text, "count:0");
    assert!(states(app.view(0)).is_empty());

    // Add first item and toggle it open on viewer 0 only.
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(states(app.view(0)), ["first:closed"]);
    assert_eq!(states(app.view(1)), ["first:closed"]);

    let opened_first = app.fire(0, click("Toggle first")).await;
    assert!(opened_first.submission.event.is_none());
    assert_eq!(states(app.view(0)), ["first:open"]);
    assert_eq!(states(app.view(1)), ["first:closed"]);

    // Adding second item must NOT inherit first's open state through Wrapper.
    let added_second = app.fire(0, click("Add")).await;
    assert!(matches!(
        added_second.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(states(app.view(0)), ["first:open", "second:closed"]);
    assert_eq!(states(app.view(1)), ["first:closed", "second:closed"]);

    // Toggle second independently, then toggle first back closed.
    let opened_second = app.fire(0, click("Toggle second")).await;
    assert!(opened_second.submission.event.is_none());
    assert_eq!(states(app.view(0)), ["first:open", "second:open"]);
    assert_eq!(states(app.view(1)), ["first:closed", "second:closed"]);

    let closed_first = app.fire(0, click("Toggle first")).await;
    assert!(closed_first.submission.event.is_none());
    assert_eq!(states(app.view(0)), ["first:closed", "second:open"]);
    assert_eq!(states(app.view(1)), ["first:closed", "second:closed"]);

    app.reload(0).await;
    assert_eq!(states(app.view(0)), ["first:closed", "second:closed"]);
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_keeps_session_toggle_and_parent_verb_working_on_same_child() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface ChildInput {
  label: string;
  add: Verb<{ text: string }>;
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.label}:{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  message: PerSpace<Default<string, "">>;
}
const seed = handler<{ text: string }, Pick<Root, "message">>(({ text }, s) => {
  s.message = text;
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls label={s.title} add={seed(s)} />
      <p>{s.message}</p>
    </main>
  ),
}));
"#;

    // Order 1: Toggle first, then Add.
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "Board:closed");
    assert_eq!(app.view(1).one("span").text, "Board:closed");
    assert_eq!(app.view(0).one("p").text, "");

    let toggled = app.fire(0, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "Board:open");
    assert_eq!(app.view(1).one("span").text, "Board:closed");

    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "hello");
    assert_eq!(app.view(1).one("p").text, "hello");
    // Viewer 0 keeps its local open state across parent commits; viewer 1 stays closed.
    assert_eq!(app.view(0).one("span").text, "Board:open");
    assert_eq!(app.view(1).one("span").text, "Board:closed");

    let toggled_back = app.fire(0, click("Toggle")).await;
    assert!(toggled_back.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "Board:closed");
    app.shutdown().await;

    // Order 2: Add first, then Toggle, then reload.
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("p").text, "hello");
        assert_eq!(app.view(viewer).one("span").text, "Board:closed");
    }

    let toggled = app.fire(0, click("Toggle")).await;
    assert!(toggled.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "Board:open");
    assert_eq!(app.view(1).one("span").text, "Board:closed");

    app.reload(0).await;
    assert_eq!(app.view(0).one("p").text, "hello");
    assert_eq!(app.view(0).one("span").text, "Board:closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_refreshes_projected_child_toggle_with_parent_collection() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Item {
  text: string;
}

interface ChildInput {
  items: Item[];
  add: Verb<{ text: string }>;
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.open ? (s.items.length === 0 ? "empty" : "populated") : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Item[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls items={s.items} add={seed(s)} />
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Toggle opens viewer 0's view even though it reads the withheld parent collection.
    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "empty");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Socket reconnect keeps the projected child's PerSession state on viewer 0
    // while viewer 1 remains closed.
    app.reconnect(0).await;
    assert_eq!(app.view(0).one("span").text, "empty");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Adding an item updates viewer 0 to "populated" while viewer 1 remains "closed".
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "populated");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Toggling back closes viewer 0 again.
    let closed = app.fire(0, click("Toggle")).await;
    assert!(matches!(closed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Re-open, then reload resets session state cleanly.
    let reopened = app.fire(0, click("Toggle")).await;
    assert!(matches!(reopened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "populated");
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_allows_child_toggle_reading_bound_parent_perspace_field() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface ChildInput {
  caption: Default<string, "fallback">;
  add: Verb<{ text: string }>;
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open" | "caption">>((_, s) => {
  s.open = s.caption === "Actual" && !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <em>{s.caption}</em>
      <span>{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  caption: PerSpace<Default<string, "Actual">>;
  message: PerSpace<Default<string, "">>;
}
const seed = handler<{ text: string }, Pick<Root, "message">>(({ text }, s) => {
  s.message = text;
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls caption={s.caption} add={seed(s)} />
      <p>{s.message}</p>
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("em").text, "Actual");
        assert_eq!(app.view(viewer).one("span").text, "closed");
    }

    let opened = app.fire(0, click("Toggle")).await;
    assert!(opened.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "hello");
    assert_eq!(app.view(1).one("p").text, "hello");
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    let closed = app.fire(0, click("Toggle")).await;
    assert!(closed.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_preserves_bound_parent_persession_field_in_child_render_and_handler() {
    for with_verb in [true, false] {
        let (verb_field, verb_button, verb_prop) = if with_verb {
            (
                "add: Verb<{ text: string }>;",
                r#"<button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>"#,
                " add={seed(s)}",
            )
        } else {
            ("", "", "")
        };
        let source = format!(
            r#"
import {{
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
}} from "@commonfabric/pattern-language";

interface ChildInput {{
  caption: PerSession<Default<string, "fallback">>;
  {verb_field}
  open: PerSession<Default<boolean, false>>;
}}
const toggle = handler<void, Pick<ChildInput, "open" | "caption">>((_, s) => {{
  s.open = s.caption === "Actual" && !s.open;
}});
const Controls = pattern((s: PatternState<ChildInput>) => ({{
  [UI]: (
    <div>
      <em>{{s.caption}}</em>
      <span>{{s.open ? "open" : "closed"}}</span>
      <button type="button" onClick={{toggle(s)}}>Toggle</button>
      {verb_button}
    </div>
  ),
}}));

interface Root {{
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  caption: PerSession<Default<string, "Actual">>;
  message: PerSpace<Default<string, "">>;
}}
const seed = handler<{{ text: string }}, Pick<Root, "message">>(({{ text }}, s) => {{
  s.message = text;
}});

export default pattern((s: PatternState<Root>) => ({{
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls caption={{s.caption}}{verb_prop} />
      <p>{{s.message}}</p>
    </main>
  ),
}}));
"#
        );
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        for viewer in [0, 1] {
            assert_eq!(app.view(viewer).one("em").text, "Actual");
            assert_eq!(app.view(viewer).one("span").text, "closed");
        }

        let opened = app.fire(0, click("Toggle")).await;
        assert!(opened.submission.event.is_none());
        assert_eq!(app.view(0).one("span").text, "open");
        assert_eq!(app.view(1).one("span").text, "closed");

        if with_verb {
            let added = app.fire(0, click("Add")).await;
            assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(0).one("p").text, "hello");
            assert_eq!(app.view(1).one("p").text, "hello");
            assert_eq!(app.view(0).one("em").text, "Actual");
            assert_eq!(app.view(0).one("span").text, "open");
            assert_eq!(app.view(1).one("span").text, "closed");
        }

        let closed = app.fire(0, click("Toggle")).await;
        assert!(closed.submission.event.is_none());
        assert_eq!(app.view(0).one("span").text, "closed");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn projected_only_root_runs_child_handler_reading_parent_collection() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open" | "items">>((_, s) => {
  s.open = s.items.length > 0;
});
const invert = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <em>{s.items.length}</em>
      <span>{s.open ? (s.items.length === 0 ? "empty" : "populated") : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={invert(s)}>Invert</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for viewer in [0, 1] {
        assert_eq!(app.view(viewer).one("em").text, "0");
        assert_eq!(app.view(viewer).one("span").text, "closed");
    }

    // Before Add, Toggle runs on the server against the empty collection and keeps "closed".
    let empty_toggle = app.fire(0, click("Toggle")).await;
    assert!(matches!(
        empty_toggle.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(0).one("span").text, "closed");

    // Add populates the parent collection; child shows 1 item.
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("em").text, "1");
    assert_eq!(app.view(1).one("em").text, "1");
    assert_eq!(app.view(0).one("span").text, "closed");

    // Toggle now reads s.items.length > 0 on the server and opens viewer 0 to "populated"
    // while viewer 1 remains "closed".
    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "populated");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Socket reconnect preserves the server-committed child session edit on viewer 0
    // while viewer 1 stays closed.
    app.reconnect(0).await;
    assert_eq!(app.view(0).one("em").text, "1");
    assert_eq!(app.view(0).one("span").text, "populated");
    assert_eq!(app.view(1).one("span").text, "closed");

    // A subsequent local Invert reads the reconciled `open = true` value and closes viewer 0.
    let closed = app.fire(0, click("Invert")).await;
    assert!(matches!(closed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Invert again re-opens viewer 0; full reload resets session state cleanly.
    let reopened = app.fire(0, click("Invert")).await;
    assert!(matches!(reopened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "populated");
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_keeps_guarded_child_draft_local_while_refreshing_child_control() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
  draft: PerSession<Default<string, "">>;
}
const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const edit = handler<{ detail: { value: string } }, Pick<ChildInput, "draft">>(({ detail }, s) => {
  s.draft = detail.value;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.open ? (s.items.length === 0 ? "empty" : "populated") : "closed"}</span>
      <cf-input value={s.items.length === 0 ? s.draft : undefined} oncf-input={edit(s)} />
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(0).one("cf-input").value, "");

    // Typing into the child's guarded editor stays local without sending a refresh payload.
    let typed = app
        .fire(
            0,
            on(
                "cf-input",
                "cf-input",
                serde_json::json!({ "value": "local draft" }),
            ),
        )
        .await;
    assert!(typed.submission.event.is_none());
    assert_eq!(app.view(0).one("cf-input").value, "local draft");
    assert_eq!(app.view(1).one("cf-input").value, "");

    // Toggling the ordinary child control still refreshes on the server while preserving the local draft.
    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "empty");
    assert_eq!(app.view(0).one("cf-input").value, "local draft");
    assert_eq!(app.view(1).one("span").text, "closed");
    assert_eq!(app.view(1).one("cf-input").value, "");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_seeds_second_subscription_with_child_controls() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.open ? (s.items.length === 0 ? "empty" : "populated") : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "empty");

    // Opening a second subscription on viewer 0 immediately renders the active child control.
    let second = app.second_subscription(0).await;
    assert_eq!(second.one("span").text, "empty");
    assert_eq!(app.view(1).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_matches_sibling_projected_children_by_instance_identity() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface FlagChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
}
const toggleFlag = handler<void, Pick<FlagChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const FlagChild = pattern((s: PatternState<FlagChildInput>) => ({
  [UI]: (
    <section>
      <span>{s.open ? (s.items.length === 0 ? "flag-empty" : "flag-full") : "flag-closed"}</span>
      <button type="button" onClick={toggleFlag(s)}>ToggleFlag</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>AddFlag</button>
    </section>
  ),
}));

interface TagChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  tag: PerSession<Default<string, "init">>;
}
const setTag = handler<void, Pick<TagChildInput, "tag">>((_, s) => {
  s.tag = "custom";
});
const TagChild = pattern((s: PatternState<TagChildInput>) => ({
  [UI]: (
    <article>
      <em>{s.items.length === 0 ? s.tag : `${s.tag}-full`}</em>
      <button type="button" onClick={setTag(s)}>SetTag</button>
      <button type="button" onClick={() => s.add({ text: "world" })}>AddTag</button>
    </article>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <FlagChild add={seed(s)} items={s.items} />
      <TagChild add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("span").text, "flag-closed");
    assert_eq!(app.view(0).one("em").text, "init");

    let flag = app.fire(0, click("ToggleFlag")).await;
    assert!(matches!(flag.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "flag-empty");
    assert_eq!(app.view(0).one("em").text, "init");

    let tag = app.fire(0, click("SetTag")).await;
    assert!(matches!(tag.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "flag-empty");
    assert_eq!(app.view(0).one("em").text, "custom");

    // Reconnect restores both sibling children's distinct PerSession types cleanly.
    app.reconnect(0).await;
    assert_eq!(app.view(0).one("span").text, "flag-empty");
    assert_eq!(app.view(0).one("em").text, "custom");
    assert_eq!(app.view(1).one("span").text, "flag-closed");
    assert_eq!(app.view(1).one("em").text, "init");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_keeps_server_child_session_across_unrelated_root_edit_and_prior_local_invert()
 {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open" | "items">>((_, s) => {
  s.open = s.items.length > 0;
});
const invert = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={invert(s)}>Invert</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
  other: PerSession<Default<boolean, false>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});
const flipOther = handler<void, Pick<Root, "other">>((_, s) => {
  s.other = !s.other;
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <p>{s.other ? "yes" : "no"}</p>
      <button type="button" onClick={flipOther(s)}>Change</button>
      <Controls add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;

    // Sequence A: server Toggle followed by an unrelated root PerSession edit
    // must keep the server-confirmed child display "open".
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    assert_eq!(app.view(0).one("p").text, "no");
    assert_eq!(app.view(0).one("span").text, "closed");

    let empty = app.fire(0, click("Toggle")).await;
    assert!(matches!(empty.outcome, Some(Outcome::Committed { .. })));
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    let changed = app.fire(0, click("Change")).await;
    assert!(matches!(changed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "yes");
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("p").text, "no");
    assert_eq!(app.view(1).one("span").text, "closed");
    app.shutdown().await;

    // Sequence B: local Invert twice (creating a local open=false overlay)
    // followed by server Toggle must supersede the older local overlay and show "open".
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let empty = app.fire(0, click("Toggle")).await;
    assert!(matches!(empty.outcome, Some(Outcome::Committed { .. })));
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));

    let first_invert = app.fire(0, click("Invert")).await;
    assert!(first_invert.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "open");
    let second_invert = app.fire(0, click("Invert")).await;
    assert!(second_invert.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "closed");

    let opened = app.fire(0, click("Toggle")).await;
    assert!(matches!(opened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    let changed = app.fire(0, click("Change")).await;
    assert!(matches!(changed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "yes");
    assert_eq!(app.view(0).one("span").text, "open");

    app.reload(0).await;
    assert_eq!(app.view(0).one("p").text, "no");
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_passes_local_child_session_input_to_server_child_handler() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open" | "items">>((_, s) => {
  s.open = s.items.length > 0 && !s.open;
});
const invert = handler<void, Pick<ChildInput, "open">>((_, s) => {
  s.open = !s.open;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <span>{s.open ? "open" : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={invert(s)}>Invert</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <Controls add={seed(s)} items={s.items} />
    </main>
  ),
}));
"#;

    // Sequence A: Add -> local Invert -> server Toggle -> consecutive server Toggles.
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));

    let inverted = app.fire(0, click("Invert")).await;
    assert!(inverted.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Server Toggle receives viewer 0's local `open = true` and closes the panel.
    let closed = app.fire(0, click("Toggle")).await;
    assert!(matches!(closed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");

    // Consecutive server Toggles alternate open -> closed while viewer 1 stays closed.
    let reopened = app.fire(0, click("Toggle")).await;
    assert!(matches!(reopened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");
    let reclosed = app.fire(0, click("Toggle")).await;
    assert!(matches!(reclosed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");
    app.shutdown().await;

    // Sequence B: Add -> local Invert -> socket reconnect -> server Toggle.
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));

    let inverted = app.fire(0, click("Invert")).await;
    assert!(inverted.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    app.reconnect(0).await;
    assert_eq!(app.view(0).one("span").text, "open");
    assert_eq!(app.view(1).one("span").text, "closed");

    let closed = app.fire(0, click("Toggle")).await;
    assert!(matches!(closed.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");
    assert_eq!(app.view(1).one("span").text, "closed");

    let reopened = app.fire(0, click("Toggle")).await;
    assert!(matches!(reopened.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "open");
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

#[tokio::test]
async fn projected_only_root_runs_server_child_handler_with_child_only_integrity_requirement() {
    let source = r#"
import {
  handler,
  pattern,
  TITLE,
  UI,
  type AuthoredByCurrentUser,
  type CurrentPrincipal,
  type Default,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type RequiresIntegrity,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Author = readonly [{ kind: "authored-by"; subject: CurrentPrincipal }];

interface Row {
  text: string;
}

interface ChildInput {
  add: Verb<{ text: string }>;
  items: Row[];
  text: RequiresIntegrity<string, Author>;
  open: PerSession<Default<boolean, false>>;
}
const toggle = handler<void, Pick<ChildInput, "open" | "items">>((_, s) => {
  s.open = s.items.length > 0;
});
const Controls = pattern((s: PatternState<ChildInput>) => ({
  [UI]: (
    <div>
      <b>{s.text}</b>
      <span>{s.open ? (s.items.length === 0 ? "empty" : "populated") : "closed"}</span>
      <button type="button" onClick={toggle(s)}>Toggle</button>
      <button type="button" onClick={() => s.add({ text: "hello" })}>Add</button>
    </div>
  ),
}));

interface Root {
  title: PerSpace<Default<string, "Board">>;
  note: PerUser<Default<string, "private">>;
  items: PerSpace<Default<Row[], []>>;
  text: AuthoredByCurrentUser<WriteAuthorizedBy<Default<string, "empty">, typeof write>>;
}
const seed = handler<{ text: string }, Pick<Root, "items">>(({ text }, s) => {
  s.items.push({ text });
});
const write = handler<void, Pick<Root, "text">>((_, s) => {
  s.text = "written";
});

export default pattern((s: PatternState<Root>) => ({
  [TITLE]: s.title,
  note: s.note,
  [UI]: (
    <main>
      <button type="button" onClick={write(s)}>Write</button>
      <Controls add={seed(s)} items={s.items} text={s.text} />
    </main>
  ),
}));
"#;

    let mut app = Harness::install(compile(source), &[1, 2]).await;
    // Before Write, `s.text` is the unauthored default, so the child's
    // `RequiresIntegrity<string, Author>` requirement is unmet for both viewers.
    assert!(texts(app.view(0), "b").is_empty());
    assert!(texts(app.view(1), "b").is_empty());

    // Viewer 0 writes `text`, satisfying the child's authorship requirement for viewer 0 only.
    let written = app.fire(0, click("Write")).await;
    assert!(matches!(written.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("b").text, "written");
    assert_eq!(app.view(0).one("span").text, "closed");
    assert!(texts(app.view(1), "b").is_empty());

    // Child's parent-bound Add commits a row.
    let added = app.fire(0, click("Add")).await;
    assert!(matches!(added.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("span").text, "closed");

    // Child's own server-handled Toggle must bind with child-derived integrity floors
    // instead of returning NotFound, and open the panel for viewer 0.
    let toggled = app.fire(0, click("Toggle")).await;
    assert!(
        matches!(toggled.outcome, Some(Outcome::Committed { .. })),
        "expected Toggle to commit, got {:?}",
        toggled.outcome
    );
    assert_eq!(app.view(0).one("span").text, "populated");
    assert!(texts(app.view(1), "b").is_empty());

    app.reload(0).await;
    assert_eq!(app.view(0).one("b").text, "written");
    assert_eq!(app.view(0).one("span").text, "closed");
    app.shutdown().await;
}

/// A press can add rows to one list in several places. The answer brings all of
/// them to each page at once.
#[tokio::test]
async fn a_press_adds_a_row_in_each_place_that_it_reaches() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Line { text: string; kind: Default<string, ""> }
interface State { lines: Default<Line[], []> }
const add = handler<void, State>((_, s) => {
  const note = (text: string) => { s.lines.push({ text, kind: "note" }); };
  const count = s.lines.length;
  s.lines.push({ text: `first ${count}` });
  if (count === 0) note("empty"); else s.lines.push({ text: `more ${count}` });
  note("last");
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button>
    {s.lines.map((line) => <p>{line.kind}:{line.text}</p>)}
  </main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let first = [":first 0", "note:empty", "note:last"];
    let second = [":first 3", ":more 3", "note:last"];
    for shown in [first.to_vec(), [first, second].concat()] {
        let answer = app.fire(0, click("Add")).await;
        assert!(matches!(answer.outcome, Some(Outcome::Committed { .. })));
        for viewer in 0..2 {
            assert_eq!(texts(app.view(viewer), "p"), shown, "viewer {viewer}");
        }
    }
    let shown = texts(app.view(0), "p");
    app.reload(1).await;
    assert_eq!(texts(app.view(1), "p"), shown);
    app.shutdown().await;
}
