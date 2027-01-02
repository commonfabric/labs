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

#[path = "gesture_delivery/asking.rs"]
mod asking;
#[path = "support/bundle.rs"]
mod bundle;
#[path = "gesture_delivery/called_lists.rs"]
mod called_lists;
#[path = "support/collection_reads.rs"]
mod collection_reads;
#[path = "gesture_delivery/emptied_fields.rs"]
mod emptied_fields;
#[allow(dead_code)]
#[path = "support/first_drawing.rs"]
mod first_drawing;
#[path = "support/gesture.rs"]
mod gesture;
#[path = "gesture_delivery/hidden_fields.rs"]
mod hidden_fields;
#[path = "gesture_delivery/missed_changes.rs"]
mod missed_changes;
#[path = "gesture_delivery/new_rows.rs"]
mod new_rows;
#[path = "gesture_delivery/own_rows.rs"]
mod own_rows;
#[path = "gesture_delivery/paired_pages.rs"]
mod paired_pages;
#[path = "gesture_delivery/part_inputs.rs"]
mod part_inputs;
#[path = "gesture_delivery/private_conditions.rs"]
mod private_conditions;
#[path = "gesture_delivery/private_presses.rs"]
mod private_presses;
#[path = "gesture_delivery/reviewed_arguments.rs"]
mod reviewed_arguments;
#[path = "gesture_delivery/shown_tab_lists.rs"]
mod shown_tab_lists;
#[path = "gesture_delivery/tab_lists.rs"]
mod tab_lists;
#[path = "gesture_delivery/updated_pattern.rs"]
mod updated_pattern;
#[path = "gesture_delivery/waiting_press.rs"]
mod waiting_press;
#[path = "../../exec/tests/support/wrapped_fields.rs"]
mod wrapped_fields;

use commonfabric_core_abi::event_arguments;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::{Reference, Value};
use commonfabric_core_ir::plan::{
    RuleTrigger, decode_executable, encode_executable, executable_hash,
};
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
async fn a_child_keeps_its_own_counter_at_each_application() {
    let source = r#"
import {pattern, handler, UI, type PatternState, type Default, type PerSpace, type PerUser, type PerSession} from "@commonfabric/pattern-language";
interface Count { count: PerSpace<Default<number, 0>> }
const bump = handler<void, Count>((_, s) => { s.count += 1; });
const Card = pattern((s: PatternState<Count & { name: string }>) => ({
  [UI]: <div><span>{s.count}</span><button onClick={bump(s)}>{s.name}</button></div>
}));
const Other = pattern((_s: PatternState<{}>) => ({
  [UI]: <div><Card name="Second"/></div>
}));
export default pattern((_s: PatternState<{}>) => ({
  [UI]: <div><Card name="First"/><Other/></div>
}));"#;
    for scope in ["PerSpace", "PerUser", "PerSession"] {
        let source = source.replace("PerSpace<", &format!("{scope}<"));
        let compiled = compile(&source);
        let lock = compiled.updated_lock.clone();
        let dir = Harness::seed(&compiled, &[1, 2]);
        let app = Harness::start(dir, compiled, &[]).await;
        let (revision, lock) =
            socket::save_pattern(app.addr, installed::id(7), &lock, 1, &source).await;
        let mut app = app.restart(compile(&source), &[1, 2]).await;
        assert_eq!(texts(app.view(0), "span"), ["0", "0"]);
        let press = app.fire(0, click("First")).await;
        if scope == "PerSession" {
            assert!(press.submission.event.is_none());
        } else {
            assert!(
                matches!(press.outcome, Some(Outcome::Committed { .. })),
                "{scope}: {:?}",
                press.outcome
            );
        }
        assert_eq!(texts(app.view(0), "span"), ["1", "0"]);
        let other = if scope == "PerSpace" { "1" } else { "0" };
        assert_eq!(texts(app.view(1), "span"), [other, "0"]);
        app.fire(1, click("Second")).await;
        assert_eq!(texts(app.view(1), "span"), [other, "1"]);
        app.reload(0).await;
        let first = if scope == "PerSession" { "0" } else { "1" };
        assert_eq!(texts(app.view(0), "span"), [first, other]);
        if scope == "PerSpace" {
            let changed = source.replace("s.count += 1", "s.count += 2");
            app.edit(&changed, lock, revision).await;
            assert_eq!(texts(app.view(0), "span"), ["1", "1"]);
            app.fire(0, click("First")).await;
            assert_eq!(texts(app.view(1), "span"), ["3", "1"]);
        } else if scope == "PerUser" {
            use commonfabric_core_abi::source::SaveResult;
            let changed = source
                .replace("Default<number, 0>", r#"Default<string, "">"#)
                .replace("s.count += 1", r#"s.count = "one""#);
            let (_, result) =
                socket::try_save_pattern(app.addr, installed::id(7), &lock, revision, &changed)
                    .await;
            let SaveResult::Rejected { diagnostics } = result else {
                panic!("{result:?}");
            };
            let reason = &diagnostics[0].message;
            assert!(
                reason.contains("count") && reason.contains("type"),
                "{reason}"
            );
            app.fire(0, click("First")).await;
            assert_eq!(texts(app.view(0), "span"), ["2", "0"]);
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_child_keeps_its_own_counter_when_a_row_moves_or_leaves_the_view() {
    counter_in_list("s.items").await;
}

#[tokio::test]
async fn a_computed_list_keeps_the_counter_of_each_source_row() {
    counter_in_list("s.items.map(item => ({name: item.name, rank: item.rank}))").await;
}

async fn counter_in_list(items: &str) {
    let source = r#"
import {pattern, handler, UI, type PatternState, type Default, type PerSpace, type PerUser, type PerSession} from "@commonfabric/pattern-language";
interface Count { count: PerSpace<Default<number, 0>> }
const bump = handler<void, Count>((_, s) => { s.count += 1; });
const Card = pattern((s: PatternState<Count & { name: string }>) => ({
  [UI]: <div><span>{s.name}:{s.count}</span><button onClick={bump(s)}>{s.name}</button></div>
}));
interface Item { name: string; rank: number }
interface State { items: Default<Item[], []>; hide: Default<boolean, false> }
const add = handler<void, State>((_, s) => {
  s.items.push({name: "One", rank: 1});
  s.items.push({name: "Two", rank: 2});
});
const move = handler<void, State>((_, s) => {
  for (const item of s.items) if (item.name === "One") item.rank = 3;
});
const filter = handler<void, State>((_, s) => { s.hide = !s.hide; });
const clear = handler<void, State>((_, s) => { for (const item of s.items) s.items.remove(item); });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={add(s)}>Add</button><button onClick={move(s)}>Move</button>
    <button onClick={filter(s)}>Filter</button><button onClick={clear(s)}>Clear</button>
    {s.items.filter(item => !s.hide || item.name !== "One").toSorted((a,b) => a.rank - b.rank)
      .map(item => <Card name={item.name}/>)}
  </div>
}));"#.replace("s.items.filter", &format!("{items}.filter"));
    for scope in ["PerSpace", "PerUser", "PerSession"] {
        let source = source.replace("PerSpace<", &format!("{scope}<"));
        let compiled = compile(&source);
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), &source, &compiled);
        installed::writer(dir.path(), 7, 2);
        let lineage = decode_executable(&compiled.plan_bytes)
            .unwrap()
            .header
            .lineage;
        let mut app = Harness::start(dir, compiled, &[1, 2]).await;
        app.fire(0, click("Add")).await;
        assert_eq!(texts(app.view(0), "span"), ["One:0", "Two:0"]);
        app.fire(0, click("One")).await;
        assert_eq!(texts(app.view(0), "span"), ["One:1", "Two:0"]);
        let other = if scope == "PerSpace" {
            "One:1"
        } else {
            "One:0"
        };
        assert_eq!(texts(app.view(1), "span"), [other, "Two:0"]);
        app.fire(0, click("Move")).await;
        assert_eq!(texts(app.view(0), "span"), ["Two:0", "One:1"]);
        app.fire(0, click("Filter")).await;
        assert_eq!(texts(app.view(0), "span"), ["Two:0"]);
        app.fire(0, click("Filter")).await;
        assert_eq!(texts(app.view(0), "span"), ["Two:0", "One:1"]);
        app.fire(1, click("Two")).await;
        assert_eq!(texts(app.view(1), "span"), ["Two:1", other]);
        app.reload(0).await;
        let first = if scope == "PerSession" {
            "One:0"
        } else {
            "One:1"
        };
        let second = if scope == "PerSpace" {
            "Two:1"
        } else {
            "Two:0"
        };
        assert_eq!(texts(app.view(0), "span"), [second, first]);
        app.fire(0, click("Clear")).await;
        assert!(texts(app.view(1), "span").is_empty());
        assert!(texts(app.view(0), "span").is_empty());
        app.fire(0, click("Add")).await;
        assert_eq!(texts(app.view(0), "span"), ["One:0", "Two:0"]);
        assert_eq!(texts(app.view(1), "span"), ["One:0", "Two:0"]);
        let dir = app.stop().await;
        let store =
            commonfabric_core_store::binding::Store::open(installed::path(dir.path(), 7)).unwrap();
        assert!(store.read(|s| s.stored_parts(lineage)).unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_child_keeps_its_own_counter_with_the_readers_of_its_row() {
    counter_of_private_recipe("listWithSkip(s.recipes)").await;
}

#[tokio::test]
async fn a_computed_recipe_keeps_its_counter_with_the_readers_of_its_row() {
    counter_of_private_recipe("listWithSkip(s.recipes).map(r => ({name: r.name}))").await;
}

async fn counter_of_private_recipe(recipes: &str) {
    let source = r#"
import { pattern, handler, UI, type PatternState, type Default, type Confidential,
  type AllowListingSkip, type CurrentPrincipal, listWithSkip } from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
interface Count { count: Default<number, 0> }
const bump = handler<void, Count>((_, s) => { s.count += 1; });
const Card = pattern((s: PatternState<Count & {name: string}>) => ({
  [UI]: <div><span>{s.count}</span><button onClick={bump(s)}>{s.name}</button></div>
}));
interface Recipe { name: string }
interface Page { recipes: AllowListingSkip<Confidential<Default<Recipe[], []>, Owner>> }
const add = handler<{name: Confidential<string, Owner>}, Page>(({name}, s) => {
  s.recipes.push({name: name + " of the day"});
});
export default pattern((s: PatternState<Page>) => {
  const put = add(s);
  return { [UI]: <div>
    <button onClick={() => put({name: "Soup"})}>Add</button>
    {listWithSkip(s.recipes).map(r => <Card name={r.name}/>)}
  </div> };
});"#.replace("listWithSkip(s.recipes)", recipes);
    let source = source.as_str();
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    installed::writer(dir.path(), 7, 2);
    let mut app = Harness::start(dir, compiled, &[1, 2]).await;
    app.fire(0, click("Add")).await;
    app.fire(0, click("Soup of the day")).await;
    assert_eq!(texts(app.view(0), "span"), ["1"]);
    assert!(!app.received(1, "Soup of the day"));
    assert!(!app.receives(2, "Soup of the day").await);
    app.reload(1).await;
    assert!(texts(app.view(1), "span").is_empty());
    assert!(
        !texts(app.view(1), "button")
            .iter()
            .any(|name| name == "Soup of the day")
    );
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_resets_its_own_shared_text_and_keeps_the_version() {
    let source = r#"
import {pattern, handler, UI, type PatternState, type Default, type Text, type TextRange} from "@commonfabric/pattern-language";
interface Note { body: Default<Text, "start">; mark?: TextRange }
const mark = handler<void, Note>((_, s) => { s.mark = s.body.range(1, 3); });
const earlier = handler<void, Note>((_, s) => { s.mark = s.body.range(2, 4, 0); });
const insert = handler<void, Note>((_, s) => { s.body.applyChanges([{from: 0, to: 0, insert: "x"}]); });
const reset = handler<void, Note>((_, s) => { s.body = "reset"; });
const Card = pattern((s: PatternState<Note>) => ({
  [UI]: <div><span>{s.body}:{s.body.version}</span><button onClick={reset(s)}>Reset</button>
    <button onClick={mark(s)}>Mark</button><button onClick={insert(s)}>Insert</button>
    <button onClick={earlier(s)}>Earlier</button>
    <p>{s.mark === undefined ? "none" : `${s.mark.from} to ${s.mark.to}`}</p>
    <cf-code-editor $value={s.body}/></div>
}));
export default pattern((_s: PatternState<{}>) => ({[UI]: <div><Card/></div>}));"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    installed::writer(dir.path(), 7, 2);
    let mut app = Harness::start(dir, compiled, &[1, 2]).await;
    assert_eq!(texts(app.view(0), "span"), ["start:0"]);
    let marked = app.fire(0, click("Mark")).await;
    assert!(
        matches!(marked.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        marked.outcome
    );
    assert_eq!(texts(app.view(1), "p"), ["1 to 3"]);
    app.fire(0, click("Insert")).await;
    app.reload(1).await;
    assert_eq!(texts(app.view(1), "p"), ["2 to 4"]);
    let earlier = app.fire(0, click("Earlier")).await;
    assert!(
        matches!(earlier.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        earlier.outcome
    );
    assert_eq!(texts(app.view(1), "p"), ["3 to 5"]);
    let press = app.fire(0, click("Reset")).await;
    assert!(
        matches!(press.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        press.outcome
    );
    app.reload(1).await;
    assert_eq!(texts(app.view(1), "span"), ["reset:2"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_keeps_its_own_counter_private_under_the_declared_floor() {
    let source = r#"
import {pattern, handler, UI, type PatternState, type Default, type Confidential, type CurrentPrincipal, type PerUser} from "@commonfabric/pattern-language";
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Rating { count: PerUser<Confidential<Default<number, 0>, Own>> }
const rate = handler<void, Rating>((_, s) => { s.count += 1; });
const Card = pattern((s: PatternState<Rating>) => ({
  [UI]: <div><span>{s.count}</span><button onClick={rate(s)}>Rate</button></div>
}));
export default pattern((_s: PatternState<{}>) => ({[UI]: <div><Card/></div>}));"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    installed::writer(dir.path(), 7, 2);
    let mut app = Harness::start(dir, compiled, &[1, 2]).await;
    app.fire(0, click("Rate")).await;
    app.reload(0).await;
    assert_eq!(texts(app.view(0), "span"), ["1"]);
    assert_eq!(texts(app.view(1), "span"), ["0"]);
    app.shutdown().await;
}

/// The kernel rejects the copy to a public field only when the rating
/// declares who can read it. Both ratings use a per-user partition.
#[tokio::test]
async fn a_computed_cards_rating_keeps_its_declared_label_when_copied() {
    let private = r#"
import {pattern, handler, UI, type PatternState, type Default, type Confidential, type CurrentPrincipal, type PerUser, type PerSpace} from "@commonfabric/pattern-language";
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Rating {
  score: PerUser<Confidential<Default<string, "">, Own>>;
  copy: PerSpace<Default<string, "">>;
}
const rate = handler<void, Rating>((_, s) => { s.score = "Five"; s.score += " stars"; });
const copy = handler<void, Rating>((_, s) => { s.copy = s.score; });
const Card = pattern((s: PatternState<Rating & {title:string}>) => ({
  [UI]: <div><span>{s.score}</span><b>{s.copy}</b>
    <button onClick={rate(s)}>{s.title}</button><button onClick={copy(s)}>Copy</button></div>
}));
interface Page { items: Default<{name: string}[], []> }
const add = handler<void, Page>((_, s) => { s.items.push({name: "Soup"}); });
export default pattern((s: PatternState<Page>) => ({[UI]: <div>
  <button onClick={add(s)}>Add</button>
  {s.items.map(item => ({title:item.name})).map(r => <Card title={r.title}/>)}
</div>}));"#;
    let public = private.replace(
        r#"Confidential<Default<string, "">, Own>"#,
        r#"Default<string, "">"#,
    );
    for (source, shared) in [(private, false), (public.as_str(), true)] {
        let compiled = compile(source);
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), source, &compiled);
        installed::writer(dir.path(), 7, 2);
        let mut app = Harness::start(dir, compiled, &[1, 2]).await;
        app.fire(0, click("Add")).await;
        app.fire(0, click("Soup")).await;
        app.reload(0).await;
        assert_eq!(texts(app.view(0), "span"), ["Five stars"]);
        assert_eq!(texts(app.view(1), "span"), [""]);
        let press = app.fire(0, click("Copy")).await;
        if shared {
            assert!(matches!(press.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(texts(app.view(0), "b"), ["Five stars"]);
        } else {
            assert!(
                matches!(press.outcome, Some(Outcome::Refused { reason }) if reason.class() == ReasonClass::Policy)
            );
            assert_eq!(texts(app.view(0), "b"), [""]);
        }
        app.reload(1).await;
        assert_eq!(
            texts(app.view(1), "b").contains(&"Five stars".to_owned()),
            shared
        );
        assert_eq!(app.receives(2, "Five stars").await, shared);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn a_chosen_pattern_keeps_its_counter_when_the_choice_changes() {
    let source = r#"
import {pattern, handler, UI, type JSX, type PatternRef, type PatternState, type Default, type PerSpace, type PerUser, type PerSession} from "@commonfabric/pattern-language";
type Choice = PatternRef<{}, {[UI]: JSX.Element}>;
interface Count { count: PerSpace<Default<number, 0>> }
const bump = handler<void, Count>((_, s) => { s.count += 1; });
const First = pattern((s: PatternState<Count>) => ({
  [UI]: <div><span>First:{s.count}</span><button onClick={bump(s)}>Bump</button></div>
}));
const Second = pattern((s: PatternState<Count>) => ({
  [UI]: <div><span>Second:{s.count}</span><button onClick={bump(s)}>Bump</button></div>
}));
interface Item { kind: Choice }
interface State { items: Default<Item[], []> }
const add = handler<void, State>((_, s) => { s.items.push({kind: First.bind({})}); });
const first = handler<void, State>((_, s) => { for (const item of s.items) item.kind = First.bind({}); });
const second = handler<void, State>((_, s) => { for (const item of s.items) item.kind = Second.bind({}); });
const clear = handler<void, State>((_, s) => { for (const item of s.items) s.items.remove(item); });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={add(s)}>Add</button><button onClick={clear(s)}>Clear</button>
    <button onClick={first(s)}>First</button><button onClick={second(s)}>Second</button>
    {s.items.map(item => <item.kind/>)}
  </div>
}));"#;
    for scope in ["PerSpace", "PerUser", "PerSession"] {
        let source = source.replace("PerSpace<", &format!("{scope}<"));
        let compiled = compile(&source);
        let lineage = decode_executable(&compiled.plan_bytes)
            .unwrap()
            .header
            .lineage;
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), &source, &compiled);
        installed::writer(dir.path(), 7, 2);
        let mut app = Harness::start(dir, compiled, &[1, 2]).await;
        app.fire(0, click("Add")).await;
        assert_eq!(texts(app.view(0), "span"), ["First:0"], "{scope}");
        let press = app.fire(0, click("Bump")).await;
        assert_eq!(
            texts(app.view(0), "span"),
            ["First:1"],
            "{scope} {:?}",
            press.outcome
        );
        let other = if scope == "PerSpace" {
            "First:1"
        } else {
            "First:0"
        };
        assert_eq!(texts(app.view(1), "span"), [other]);
        app.fire(0, click("Second")).await;
        assert_eq!(texts(app.view(0), "span"), ["Second:0"]);
        app.fire(0, click("Bump")).await;
        app.fire(0, click("Bump")).await;
        assert_eq!(texts(app.view(0), "span"), ["Second:2"]);
        app.fire(0, click("First")).await;
        assert_eq!(texts(app.view(0), "span"), ["First:1"]);
        app.reload(0).await;
        let first = if scope == "PerSession" {
            "First:0"
        } else {
            "First:1"
        };
        assert_eq!(texts(app.view(0), "span"), [first]);
        app.fire(0, click("Second")).await;
        let second = if scope == "PerSession" {
            "Second:0"
        } else {
            "Second:2"
        };
        assert_eq!(texts(app.view(0), "span"), [second]);
        app.fire(0, click("Clear")).await;
        assert!(texts(app.view(0), "span").is_empty());
        let dir = app.stop().await;
        let store =
            commonfabric_core_store::binding::Store::open(installed::path(dir.path(), 7)).unwrap();
        assert!(store.read(|s| s.stored_parts(lineage)).unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_chosen_part_and_its_page_keep_separate_session_counters() {
    let source = r#"
import {pattern, handler, UI, type JSX, type PatternRef, type PatternState, type Default, type PerSpace, type PerSession} from "@commonfabric/pattern-language";
type Choice = PatternRef<{}, {[UI]: JSX.Element}>;
interface Count { count: PerSession<Default<number, 0>> }
const bump = handler<void, Count>((_, s) => { s.count += 1; });
const Counter = pattern((s: PatternState<Count & {name:string}>) => ({
  [UI]: <div><span>{s.name}:{s.count}</span><button onClick={bump(s)}>{s.name}</button></div>
}));
interface Card { value: PerSpace<Default<number, 0>> }
const more = handler<void, Card>((_, s) => { s.value += 1; });
const First = pattern((s: PatternState<Card>) => ({
  [UI]: <div><b>{s.value}</b><button onClick={more(s)}>More</button><Counter name="Inside"/></div>
}));
interface Page { cards: Default<{kind:Choice}[], []> }
const add = handler<void, Page>((_, s) => { s.cards.push({kind: First.bind({})}); });
export default pattern((s: PatternState<Page>) => ({
  [UI]: <div><Counter name="Outside"/><button onClick={add(s)}>Add</button>
    {s.cards.map(card => <card.kind/>)}
  </div>
}));"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    installed::writer(dir.path(), 7, 2);
    let mut app = Harness::start(dir, compiled, &[1, 2]).await;
    app.fire(0, click("Add")).await;
    for (person, button) in [
        (0, "Outside"),
        (0, "Inside"),
        (0, "Inside"),
        (1, "More"),
        (1, "Inside"),
    ] {
        let press = app.fire(person, click(button)).await;
        assert!(
            matches!(press.outcome, Some(Outcome::Committed { .. })),
            "{button} {:?}",
            press.outcome
        );
    }
    assert_eq!(texts(app.view(0), "b"), ["1"]);
    assert_eq!(texts(app.view(0), "span"), ["Outside:1", "Inside:2"]);
    assert_eq!(texts(app.view(1), "span"), ["Outside:0", "Inside:1"]);
    app.reload(0).await;
    assert_eq!(texts(app.view(0), "span"), ["Outside:0", "Inside:0"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_child_writes_a_passed_field_in_the_pages_scope() {
    let source = r#"
import {pattern, handler, UI, type PatternState, type Default, type PerSpace, type PerUser} from "@commonfabric/pattern-language";
interface Props { value: PerSpace<number> }
const bump = handler<void, Props>((_, s) => { s.value = s.value + 1; });
const Card = pattern((s: PatternState<Props>) => ({
  [UI]: <button onClick={bump(s)}>Bump</button>
}));
interface State { count: PerSpace<Default<number, 0>> }
export default pattern((s: PatternState<State>) => ({
  [UI]: <div><span>{s.count}</span><Card value={s.count} /></div>
}));"#;
    for (scope, second) in [("PerSpace", "1"), ("PerUser", "0")] {
        let source = source.replace("PerSpace<", &format!("{scope}<"));
        let compiled = compile(&source);
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), &source, &compiled);
        installed::writer(dir.path(), 7, 2);
        use commonfabric_core_store::{binding::Store, members::Subject};
        Store::open(installed::path(dir.path(), 7))
            .unwrap()
            .set_member(Subject::Everyone, Some(Role::Reader))
            .unwrap();
        let mut app = Harness::start(dir, compiled, &[1, 2, 3]).await;
        assert_eq!(texts(app.view(0), "span"), ["0"]);
        let press = app.fire(0, click("Bump")).await;
        assert!(
            matches!(press.outcome, Some(Outcome::Committed { .. })),
            "{scope}: {:?}",
            press.outcome
        );
        assert_eq!(texts(app.view(0), "span"), ["1"]);
        assert_eq!(texts(app.view(1), "span"), [second]);
        let shared = scope == "PerSpace";
        if shared {
            let refused = app.fire(2, click("Bump")).await;
            assert!(
                matches!(refused.outcome, Some(Outcome::Refused { .. })),
                "{:?}",
                refused.outcome
            );
            assert_eq!(texts(app.view(0), "span"), ["1"]);
        }
        let other = app.fire(1, click("Bump")).await;
        assert!(
            matches!(other.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            other.outcome
        );
        app.reload(0).await;
        app.reload(1).await;
        for viewer in [0, 1] {
            assert_eq!(
                texts(app.view(viewer), "span"),
                [if shared { "2" } else { "1" }]
            );
        }
        app.shutdown().await;
    }
}

/// The page can show a static child before and after it obtains a list.
/// The child's button needs no output row to supply its arguments.
#[tokio::test]
async fn an_applied_handler_on_a_static_button_needs_no_output_row() {
    let source = r#"
import {handler, pattern, UI, type PatternState, type PerSpace} from "@commonfabric/pattern-language";
const press = handler<void, {}>(() => { return "pressed"; });
const Card = pattern((s: PatternState<{}>) => ({
  [UI]: <button onClick={press(s)}>Static</button>
}));
interface State { labels?: PerSpace<string[]> }
const fill = handler<void, State>((_, s) => { s.labels = ["Fig"]; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={fill(s)}>Fill</button>
    <Card />
    {s.labels ? <ul>{s.labels.map(label => <li>{label}</li>)}</ul> : <p>none</p>}
  </main>
}));"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    let mut app = Harness::start(dir, compiled, &[1]).await;
    assert_eq!(texts(app.view(0), "p"), ["none"]);
    for button in ["Static", "Fill", "Static"] {
        let reply = app.fire(0, click(button)).await;
        assert!(
            matches!(reply.outcome, Some(Outcome::Committed { .. })),
            "{button}: {:?}",
            reply.outcome
        );
    }
    assert_eq!(texts(app.view(0), "li"), ["Fig"]);
    app.shutdown().await;
}

/// The handler belongs to the card. Its plan differs from the one installed
/// for the page even when the page has not changed.
#[tokio::test]
async fn an_applied_handler_uses_the_row_in_the_review_path() {
    let source = r#"
import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type Input = {title:string};
const open = handler<{title:string},{}>(({title})=>{return title;});
const Card = pattern((s:PatternState<Input>)=>{
  const show = open(s);
  return {[UI]:<button onClick={()=>show({title:s.title})}>{s.title}</button>};
});
type State = {rows:Default<{title:string}[],[]>};
const populate = handler<void,State>((_,s)=>{
  s.rows.push({title:"One"});
  s.rows.push({title:"Two"});
  s.rows.push({title:"Three"});
});
export default pattern((s:PatternState<State>)=>({[UI]:<main><button onClick={populate(s)}>Populate</button>{s.rows.map(r=><Card title={r.title}/>)}</main>}));
"#;
    let compiled = compile(source);
    let child = compiled.links[0].plan_hash;
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    let mut app = Harness::start(dir, compiled, &[1]).await;
    let populated = app.fire(0, click("Populate")).await;
    assert!(
        matches!(populated.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        populated.outcome
    );
    let mut submission = app.submit(0, click("Three"));
    let event = submission.event.as_mut().unwrap();
    assert_eq!(event.plan, Some(child));
    let mut statement =
        commonfabric_core_protocol::statement::Statement::decode(&event.statement).unwrap();
    let path = &mut statement.control.as_mut().unwrap().at.path;
    assert_eq!(path.len(), 1);
    path[0].row = [0; 32];
    event.statement = statement.encode().unwrap();
    let stale = app.settle(submission).await;
    assert!(!matches!(stale.outcome, Some(Outcome::Committed { .. })));
    let press = app.fire(0, click("Three")).await;
    app.shutdown().await;
    assert!(
        matches!(press.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        press.outcome
    );
}

#[tokio::test]
async fn exported_click_commits_broadcasts_and_survives_reload() {
    check_counter(COUNTER, true).await;
}

/// CORE-111. After the first write, eight more cost 990,400 units.
/// Losing either credit would put this press over the fuel limit.
#[tokio::test]
async fn a_press_that_sends_the_same_text_twice_predicts_and_commits_both_copies() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State = { kept: Default<string[], []> };
const save = handler<{ texts: string[]; writes: number }, State>(({ texts, writes }, s) => {
  for (let i = 0; i < writes; i++) s.kept = texts;
});
export default pattern((s: PatternState<State>) => {
  const keep = save(s);
  const part = "TEXT";
  return { [UI]: <div>
    <button onClick={() => keep({ texts: [part, part], writes: 10 })}>Too many</button>
    <button onClick={() => keep({ texts: [part, part], writes: 9 })}>Save</button>
    <span>{s.kept.length}</span>
  </div> };
});
"#
    .replace("TEXT", &"x".repeat(61_900));
    let mut app = Harness::install(compile(&source), &[1]).await;
    let stopped = app.fire(0, click("Too many")).await;
    assert!(stopped.submission.predicted.refused);
    assert!(stopped.submission.event.is_none());
    assert_eq!(app.view(0).one("span").text, "0");
    let result = app.fire(0, click("Save")).await;
    assert_eq!(result.submission.predicted.one("span").text, "2");
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    app.reload(0).await;
    assert_eq!(app.view(0).one("span").text, "2");
    app.shutdown().await;
}

#[tokio::test]
async fn a_readable_text_property_allows_the_count_to_change_before_the_reply() {
    let source = COUNTER.replace("<span>", r#"<input value={`Count ${s.count}`} /><span>"#);
    check_counter(&source, true).await;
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

/// The server draws a page that shows values of other instances. A value that
/// belongs to this tab alone still changes without waiting for the server, which
/// then opens the section that depends on it.
#[tokio::test]
async fn a_tab_changes_at_once_beside_values_of_other_instances() {
    let tab = COUNTER
        .replace(
            "{ handler,",
            "{ handler, type InstanceRef, type PerSession,",
        )
        .replace("count: PerSpace<", "count: PerSession<")
        .replace("<span>", "{s.count > 0 ? <b>open</b> : null}<span>");
    let card = "InstanceRef<{title: string}>";
    let list = tab
        .replace(
            "State {",
            &format!("State {{ cards: PerSpace<Default<{{card: {card}}}[], []>>;"),
        )
        .replace("<span>", "{s.cards.map(c => <p>{c.card.title}</p>)}<span>");
    let place = tab
        .replace("State {", &format!("State {{ card?: PerSpace<{card}>;"))
        .replace(
            "<span>",
            "{s.card === undefined ? null : <p>{s.card.title}</p>}<span>",
        );
    for source in [list, place] {
        let mut app = Harness::install(compile(&source), &[1]).await;
        let press = app.fire(0, click("Bump")).await;
        let predicted = press.submission.predicted;
        assert_eq!(predicted.one("span").text, "1", "{source}");
        assert_eq!(app.view(0).one("b").text, "open", "{source}");
        app.shutdown().await;
    }
}

/// Bob sees two pending notes. Alice closes the list before his press arrives,
/// so the server creates a single late note instead.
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
    assert_eq!(texts(&added.predicted, "p"), ["first", "second"]);
    assert!(texts(app.view(0), "p").is_empty());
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

/// A nested part calls verbs with no arguments, a text or the input event.
#[tokio::test]
async fn a_button_in_a_part_calls_a_verb_without_a_record() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, UI, type Verb } from "@commonfabric/pattern-language";
type State = { pages: Default<number, 0>; name: Default<string, "nobody"> };
type Verbs = { page: Verb<void>; call: Verb<string>; typed: Verb<{detail:{value:string}}> };
const typed = handler<{detail:{value:string}}, State>(({detail}, s) => { s.name = detail.value; });
const page = handler<void, State>((_, s) => { s.pages = s.pages + 1; });
const call = handler<string, State>((name, s) => { s.name = name; });
const Inner = pattern((s: PatternState<Verbs>) => ({ [UI]: <div>
  <cf-input oncf-input={s.typed}/>
  <button onClick={() => s.page()}>Inner page</button>
  <button onClick={() => s.call("Bea")}>Bea</button>
</div> }));
const Outer = pattern((s: PatternState<Verbs>) => ({ [UI]: <div>
  <button onClick={s.page}>Page</button>
  <button onClick={() => s.call("Ada")}>Ada</button>
  <Inner page={s.page} call={s.call} typed={s.typed} />
</div> }));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main><Outer page={page(s)} call={call(s)} typed={typed(s)} /><p>{s.pages}</p><p>{s.name}</p></main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    for (button, shown) in [
        ("Page", ["1", "nobody"]),
        ("Inner page", ["2", "nobody"]),
        ("Ada", ["2", "Ada"]),
        ("Bea", ["2", "Bea"]),
    ] {
        let outcome = app.fire(0, click(button)).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{button}: {outcome:?}"
        );
        assert_eq!(texts(app.view(0), "p"), shown, "{button}");
    }
    app.fire(0, edit("Mia")).await;
    assert_eq!(texts(app.view(0), "p"), ["2", "Mia"]);
    app.shutdown().await;
}

/// A handler takes the selection of an editor whole, or single fields of it.
#[tokio::test]
async fn a_handler_bound_without_an_arrow_gets_the_selection() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type Text, UI,
} from "@commonfabric/pattern-language";
type Selection = {
  detail: { from: number; to: number; version: number; hasUnconfirmedBefore: boolean };
};
type Note = { body: Default<Text, "abc">; shown: Default<string, "nothing"> };
const select = handler<Selection, Pick<Note, "shown">>(({ detail }, s) => {
  const { from, to, version, hasUnconfirmedBefore } = detail;
  s.shown = `${from} to ${to} of ${version}, ${hasUnconfirmedBefore}`;
});
const end = handler<{ to: number }, Pick<Note, "shown">>(({ to }, s) => {
  s.shown = `up to ${to}`;
});
export default pattern((s: PatternState<Note>) => ({
  [UI]: <div>
    <cf-code-editor $value={s.body} oncf-selection-change={select(s)}/>
    <cf-code-editor
      $value={s.body}
      oncf-selection-change={(e) => end(s)({ to: e.detail.to })}
    />
    <h4>{s.shown}</h4>
  </div>,
}));"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    let detail = json!({"from": 1, "to": 3, "version": 7, "hasUnconfirmedBefore": true});
    for (editor, shown) in ["1 to 3 of 7, true", "up to 3"].into_iter().enumerate() {
        let select = on("cf-code-editor", "cf-selection-change", detail.clone());
        app.fire(0, select.nth(editor)).await;
        assert_eq!(app.view(0).one("h4").text, shown);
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

/// Only `rename` writes the title. A child shows it, and changes it through the
/// verb that the page passes.
#[tokio::test]
async fn a_child_uses_a_field_that_only_its_page_writes() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, UI, type Verb, type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";
interface State { title: WriteAuthorizedBy<Default<string, "">, typeof rename> }
const rename = handler<{ text: string }, State>(({ text }, s) => { s.title = text; });
const Eat = pattern((s: PatternState<{ text: string; rename: Verb<{ text: string }> }>) => ({
  [UI]: <div>
    <h4>{s.text || "nothing"}</h4>
    <button onClick={() => s.rename({ text: `${s.text} core` })}>Eat</button>
  </div>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={() => rename(s)({ text: "Pear" })}>Pear</button>
    <Eat text={s.title} rename={rename(s)} />
  </main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    assert_eq!(app.view(0).one("h4").text, "nothing");
    for (press, shown) in [("Pear", "Pear"), ("Eat", "Pear core")] {
        app.fire(0, click(press)).await;
        assert_eq!(app.view(0).one("h4").text, shown, "{press}");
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

/// A person moves a row to a zone in another part of the page. The page of the
/// second person shows the rows only after they ask for them.
#[tokio::test]
async fn a_drop_takes_only_a_row_that_this_page_shows() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI,
} from "@commonfabric/pattern-language";
interface Thing { name: string; moved: Default<number, 0> }
interface Note { name: string; moved: Default<number, 0> }
interface State {
  things: PerSpace<Default<Thing[], []>>;
  notes: PerSpace<Default<Note[], []>>;
  all: PerSession<Default<boolean, false>>;
}
const add = handler<void, State>((_, s) => {
  s.things.push({ name: "Pear" });
  s.notes.push({ name: "Letter" });
});
const show = handler<void, State>((_, s) => { s.all = !s.all; });
const move = handler<{ detail: { sourceCell: Thing } }, State>(({ detail }) => {
  detail.sourceCell.moved = detail.sourceCell.moved + 1;
});
export default pattern((s: PatternState<State>) => ({
  [UI]: <main>
    <button onClick={add(s)}>Add</button>
    <button onClick={show(s)}>All</button>
    <h2>{s.things.map((thing) => <b>{thing.name} {thing.moved}</b>)}</h2>
    {s.all && <section>
      {s.things.map((thing) => <cf-drag-source $cell={thing}>{thing.name}</cf-drag-source>)}
      {s.notes.map((note) => <cf-drag-source $cell={note}>{note.name}</cf-drag-source>)}
    </section>}
    {s.things.map((thing) => <cf-drop-zone oncf-drop={move(s)}>{thing.name}</cf-drop-zone>)}
  </main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    app.fire(0, click("Add")).await;
    app.fire(0, click("All")).await;
    let cells: Vec<_> = app
        .view(0)
        .all("cf-drag-source")
        .map(|source| (source.text.clone(), source.cell.clone()))
        .collect();
    let [(pear, thing), (letter, note)] = cells.as_slice() else {
        panic!("{cells:?}")
    };
    assert_eq!([pear, letter], ["Pear", "Letter"]);
    let drop = |row: &serde_json::Value| on("cf-drop-zone", "cf-drop", json!({"sourceCell": row}));

    let result = app.fire(0, drop(thing)).await;
    assert!(
        matches!(result.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        result.outcome
    );
    assert_eq!(app.view(1).one("b").text, "Pear 1");

    // The same answer to a row that is there and one that never was.
    let mut unknown = thing.clone();
    unknown["id"] = "ab".repeat(32).into();
    for (viewer, row) in [
        (0, note),
        (0, &unknown),
        (1, thing),
        (1, note),
        (1, &unknown),
    ] {
        let result = app.fire(viewer, drop(row)).await;
        assert!(result.submission.predicted.refused, "{viewer} {row}");
        assert!(result.submission.event.is_none(), "{viewer} {row}");
    }
    app.fire(1, click("All")).await;
    let result = app.fire(1, drop(thing)).await;
    assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
    // Without the list, the page shows the name and not the row.
    app.fire(0, click("All")).await;
    let result = app.fire(0, drop(thing)).await;
    assert!(result.submission.predicted.refused);
    for viewer in [0, 1] {
        app.reload(viewer).await;
        assert_eq!(app.view(viewer).one("b").text, "Pear 2");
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

/// The child's handler gets the object with the event, since no field stores it.
#[tokio::test]
async fn a_child_handles_an_object_that_its_page_writes() {
    let source = r#"
import {
  type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type Both = { title: string; price: string };
interface State { title: Default<string, "Pear"> }
interface Part { both: Both; presses: PerSession<Default<number, 0>> }
const use = handler<{ both: Both }, Pick<Part, "presses">>(({ both }, s) => {
  if (both.title === "Pear" && both.price === "x") s.presses += 1;
});
const Pair = pattern((s: PatternState<Part>) => ({
  [UI]: <div>
    <button onClick={() => use(s)({ both: s.both })}>Use</button>
    <h4>{`${s.both.title} ${s.both.price} ${s.presses}`}</h4>
  </div>,
}));
export default pattern((s: PatternState<State>) => ({
  [UI]: <main><Pair both={{ title: s.title, price: "x" }} /></main>,
}));"#;
    let mut app = Harness::install(compile(source), &[1]).await;
    assert_eq!(app.view(0).one("h4").text, "Pear x 0");
    app.fire(0, click("Use")).await;
    assert_eq!(app.view(0).one("h4").text, "Pear x 1");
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
    let rows = app
        .stored_rows(&plan, &format!("{}/PerUser", plan.root))
        .await;
    let owners = rows.iter().map(|row| row.owner).collect::<Vec<_>>();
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
    check_publication(compile(EDITOR), true).await;
    // Looking up a blocked draft requires the server to read the list.
    let moderated = EDITOR
        .replace(
            "interface State {",
            "interface State { blocked: PerSpace<Default<{text:string}[], []>>;",
        )
        .replace(
            "  s.published =",
            r#"  for (const line of s.blocked) {
    if (line.text === s.draft) throw new Error("Blocked");
  }
  s.published ="#,
        );
    check_publication(compile(&moderated), false).await;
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
    assert!(has_text(&app.resumed_values(0).unwrap(), "Bread"));
    let save = app.submit(0, click("Save draft"));
    app.lose_reply(&save).await;
    assert_eq!(app.view(0).one("span").text, "");
    let saved = app.settle(save).await;
    assert!(matches!(saved.outcome, Some(Outcome::Committed { .. })));
    assert_eq!(app.view(0).one("p").text, "Bread");
    let kept = app.resumed_values(0).unwrap();
    assert!(!has_text(&kept, "Bread"), "{kept:?}");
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

// A required field becomes optional. A row that the page got before the save
// has a value in it, and a later one need not.
#[tokio::test]
async fn a_page_shows_rows_with_and_without_a_field_that_became_optional() {
    let first = people(
        "name: string; town: string",
        "name: \"Ada\", town: \"London\"",
        "<p>{person.name} from {person.town}.</p>",
    );
    let optional = people(
        "name: string; town?: string",
        "name: \"Grace\"",
        "<p>{person.name} from {person.town ?? \"nowhere\"}.</p>",
    );
    let after = [
        "AddAda from London.",
        "AddAda from London.Grace from nowhere.",
    ];
    let app = pages_show_saves(&first, "AddAda from London.", &[(&optional, after)]).await;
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
                reason: Reason::new(ReasonClass::Role(Role::Owner))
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
    // Both people press before they know who owns the counter.
    let pending = app.submit(1, click("Bump"));
    assert!(pending.event.is_some());
    let owner = app.fire(0, click("Bump")).await;
    assert!(
        matches!(owner.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        owner.outcome
    );
    assert_eq!(app.view(1).one("span").text, "1");
    let visitor = app.settle(pending).await;
    assert!(
        matches!(visitor.outcome, Some(Outcome::Refused { .. })),
        "{:?}",
        visitor.outcome
    );
    assert_eq!(visitor.submission.predicted.one("span").text, "1");
    assert!(!visitor.submission.predicted.refused);
    assert!(app.view(1).refused);
    assert_eq!(visitor.broadcasts, 0);

    // With the owner known, the same guard refuses before sending the press.
    let refused = app.fire(1, click("Bump")).await;
    assert!(refused.submission.event.is_none());
    assert!(refused.submission.predicted.refused);
    assert_eq!(refused.broadcasts, 0);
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

/// A photo and an open card name a stop that another window removes.
#[tokio::test]
async fn a_page_stays_open_when_another_window_removes_a_row_that_it_refers_to() {
    let source = r#"import { type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Photo { caption: string; stop: Stop; also?: Stop }
type State = {
  stops: Default<Stop[], []>;
  photos: Default<Photo[], []>;
  kept?: PerUser<Stop>;
  open?: PerSession<Stop>;
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const photo = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop === undefined) return;
  s.photos.push({ caption: "Boats", stop, also: stop });
});
const keep = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.kept = stop;
});
const show = handler<void, State>((_, s) => { s.open = s.stops.at(0); });
const report = handler<void, State>((_, s) => {
  const caption = s.open === undefined ? "Nothing is open" : s.open.name;
  const photo = s.photos.at(0);
  if (photo !== undefined) photo.caption = caption;
});
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={photo(s)}>Photo</button>
  <button onClick={keep(s)}>Keep</button>
  <button onClick={show(s)}>Show</button>
  <button onClick={remove(s)}>Remove</button>
  <button onClick={report(s)}>Report</button>
  <b>{s.stops.length}</b>
  {s.photos.map((p) => <p><i>{p.caption}</i><em>{p.stop.name}</em><strong>{p.also?.name ?? "none"}</strong></p>)}
  <small>{s.kept?.name ?? "none"}</small>
  <span>{s.open?.name ?? "none"}</span>
</main> }));"#;
    let compiled = compile(source);
    let texts = |app: &Harness, viewer: usize| {
        let view = app.view(viewer);
        assert!(!view.refused, "{viewer}");
        ["b", "i", "em", "strong", "small"].map(|tag| view.one(tag).text.clone())
    };
    // Two windows of one person, and a second person.
    let signers = [1, 1, 2];
    let mut app = Harness::install(compiled.clone(), &signers).await;
    for name in ["Add", "Photo", "Keep"] {
        let done = app.fire(0, click(name)).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
    }
    for viewer in 0..3 {
        app.fire(viewer, click("Show")).await;
        assert_eq!(app.view(viewer).one("span").text, "Harbor");
    }
    assert_eq!(texts(&app, 1), ["1", "Boats", "Harbor", "Harbor", "Harbor"]);
    assert_eq!(texts(&app, 2), ["1", "Boats", "Harbor", "Harbor", "none"]);
    let report = async |app: &mut Harness, caption: &str| {
        let outcome = app.fire(1, click("Report")).await.outcome;
        let committed = matches!(outcome, Some(Outcome::Committed { .. }));
        assert!(committed, "{caption}: {outcome:?}");
        for viewer in 0..3 {
            assert_eq!(app.view(viewer).one("i").text, caption, "{viewer}");
        }
    };
    report(&mut app, "Harbor").await;

    let removed = app.fire(0, click("Remove")).await;
    assert!(matches!(removed.outcome, Some(Outcome::Committed { .. })));
    for viewer in 0..3 {
        assert_eq!(texts(&app, viewer), ["0", "Harbor", "", "none", "none"]);
        assert_eq!(app.view(viewer).one("span").text, "none");
    }
    // The field of the tab is absent for a handler as well.
    let caption = "Nothing is open";
    report(&mut app, caption).await;
    // The page goes on working in each window.
    for (viewer, stops) in [(0, "1"), (1, "2"), (2, "3")] {
        app.fire(viewer, click("Add")).await;
        assert_eq!(texts(&app, viewer), [stops, caption, "", "none", "none"]);
        app.fire(viewer, click("Show")).await;
        assert_eq!(app.view(viewer).one("span").text, "Harbor");
    }
    app.reload(1).await;
    assert_eq!(texts(&app, 1), ["3", caption, "", "none", "none"]);
    let app = app.restart(compiled.clone(), &signers).await;
    for viewer in 0..3 {
        assert_eq!(texts(&app, viewer), ["3", caption, "", "none", "none"]);
    }
    // The new caption left both references of the photo as they were.
    let photos = format!("{}.photos", compiled.root);
    let rows = app.stored_rows(&compiled, &photos).await;
    let [photo] = rows.as_slice() else {
        panic!("{rows:?}")
    };
    let references = photo.fields.values().filter_map(|value| match value {
        commonfabric_core_store::schema::Value::Ref(id) => Some(id),
        _ => None,
    });
    let references = references.collect::<Vec<_>>();
    assert!(
        matches!(references[..], [stop, also] if stop == also),
        "{photo:?}"
    );
}

/// A stored selection can name a row outside the index window. A lookup
/// that finds no row settles that selection without scanning the list.
#[tokio::test]
async fn a_page_with_a_window_loses_a_removed_selection() {
    let source = r#"import { type Default, generateText, handler, pattern, type PatternState, type PerUser, UI } from "@commonfabric/pattern-language";
interface Stop { name: string; at: number }
type State = { stops: Default<Stop[], []>; kept?: PerUser<Stop> };
const add = handler<void, State>((_, s) => {
  s.stops.push({ name: "Harbor", at: 1 });
  for (const at of [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21]) {
    s.stops.push({ name: "Pier", at });
  }
});
const keep = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.kept = stop;
});
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={keep(s)}>Keep</button>
  <button onClick={remove(s)}>Remove</button>
  <i>{s.kept?.name ?? "none"}</i>
  {s.stops.toSorted((a, b) => b.at - a.at).slice(0, 20).map(stop => <p>{stop.name}</p>)}
  <em>{generateText({ prompt: "" }).result ?? "idle"}</em>
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for (viewer, name, expected) in [
        (1, "Add", "none"),
        (0, "Keep", "Harbor"),
        (1, "Remove", "none"),
    ] {
        let outcome = app.fire(viewer, click(name)).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{name}: {outcome:?}"
        );
        assert_eq!(app.view(0).all("p").count(), 20, "{name}");
        assert!(app.view(0).all("p").all(|row| row.text == "Pier"), "{name}");
        assert_eq!(app.view(0).one("i").text, expected, "{name}");
    }
    app.shutdown().await;
}

/// A page shows only whether it refers to a stop. No view reads the list, so the
/// removal is the only change that concerns the page, and other changes of the
/// list leave it out.
#[tokio::test]
async fn a_page_that_reads_no_list_learns_that_its_row_was_removed() {
    let source = r#"import { type Default, generateText, handler, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
type State = {
  stops: Default<Stop[], []>;
  kept?: PerUser<Stop>;
  open?: PerSession<Stop>;
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const rename = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) stop.name = "Pier";
});
const keep = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.kept = stop;
});
const show = handler<void, State>((_, s) => { s.open = s.stops.at(0); });
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={rename(s)}>Rename</button>
  <button onClick={keep(s)}>Keep</button><button onClick={show(s)}>Show</button>
  <button onClick={remove(s)}>Remove</button>
  <i>{s.kept === undefined ? "none" : "one"}</i>
  <b>{s.open === undefined ? "none" : "one"}</b>ANSWER
</main> }));"#;
    let answer = r#"<em>{generateText({ prompt: "" }).result ?? "idle"}</em>"#;
    for (page, answer) in [("engine", ""), ("directory", answer)] {
        let plan = compile(&source.replace("ANSWER", answer));
        let mut app = Harness::install(plan, &[1, 2]).await;
        let shown = |app: &Harness| ["i", "b"].map(|tag| app.view(0).one(tag).text.clone());
        for (viewer, name, expected) in [
            (1, "Add", ["none", "none"]),
            (0, "Keep", ["one", "none"]),
            (0, "Show", ["one", "one"]),
            (1, "Add", ["one", "one"]),
            (1, "Rename", ["one", "one"]),
            (1, "Remove", ["none", "none"]),
            (1, "Add", ["none", "none"]),
            // The tab names another stop, and then that one goes too.
            (0, "Show", ["none", "one"]),
            (1, "Remove", ["none", "none"]),
        ] {
            let outcome = app.fire(viewer, click(name)).await.outcome;
            // A press that changes only the tab sends nothing.
            let done = matches!(outcome, Some(Outcome::Committed { .. }) | None);
            assert!(done, "{page} {name}: {outcome:?}");
            assert_eq!(shown(&app), expected, "{page}: {name}");
        }
        app.shutdown().await;
    }
}

/// Each person has their own stops, and everyone sees the photos. A person who
/// cannot see a stop that a photo names sees the same after it is removed, and
/// their open page gets no more updates than for a new name of the stop.
#[tokio::test]
async fn a_removed_row_sends_nothing_to_a_person_who_could_not_see_it() {
    let source = r#"import { type Default, handler, isUnavailable, pattern, type PatternState, type PerUser, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Photo { caption: string; stop: Stop; also?: Stop }
type State = { stops: PerUser<Default<Stop[], []>>; photos: Default<Photo[], []> };
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const photo = handler<{ stop: Stop }, State>(({ stop }, s) => { s.photos.push({ caption: "Boats", stop, also: stop }); });
const rename = handler<void, State>((_, s) => { for (const stop of s.stops) stop.name = "Market"; });
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
const caption = handler<void, State>((_, s) => { for (const p of s.photos) p.caption = "Ships"; });
export default pattern((s: PatternState<State>) => {
  const link = photo(s);
  return { link, [UI]: <main>
    <button onClick={add(s)}>Add</button>
    {s.stops.map((stop) => <button onClick={() => link({ stop })}>Photo</button>)}
    <button onClick={rename(s)}>Rename</button>
    <button onClick={remove(s)}>Remove</button>
    <button onClick={caption(s)}>Caption</button>
    {s.photos.map((p) => <p><i>{p.caption}</i><em>{isUnavailable(p.stop.name) ? "not here" : p.stop.name}</em><strong>{p.also?.name ?? "none"}</strong></p>)}
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let texts = |app: &Harness, viewer: usize| {
        let view = app.view(viewer);
        assert!(!view.refused, "{viewer}");
        ["i", "em", "strong"].map(|tag| view.one(tag).text.clone())
    };
    let press = async |app: &mut Harness, name: &str| {
        let done = app.fire(0, click(name)).await;
        let committed = matches!(done.outcome, Some(Outcome::Committed { .. }));
        assert!(committed, "{name}: {:?}", done.outcome);
        done.broadcasts
    };
    press(&mut app, "Add").await;
    press(&mut app, "Photo").await;
    assert_eq!(texts(&app, 0), ["Boats", "Harbor", "Harbor"]);
    let hidden = texts(&app, 1);
    assert_eq!(hidden[..2], ["Boats", "not here"]);
    let mut updates = Vec::new();
    for name in ["Rename", "Remove", "Add"] {
        updates.push(press(&mut app, name).await);
        assert_eq!(texts(&app, 1), hidden, "{name}");
    }
    assert_eq!(updates, [0, 0, 0]);
    assert_eq!(texts(&app, 0)[1], "not here");
    // The page still gets what its person may see.
    assert_eq!(press(&mut app, "Caption").await, 1);
    assert_eq!(texts(&app, 1)[0], "Ships");
    app.shutdown().await;
}

/// Photos name a stop and an earlier photo. `READS` is what the page asks.
const PHOTOS: &str = r#"import { type Default, handler, pattern, type PatternState, type PerSession, searchText, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Photo { caption: string; stop: Stop; also?: Stop; after?: Photo }
type State = {
  stops: Default<Stop[], []>;
  photos: Default<Photo[], []>;
  open?: PerSession<Stop>;
  plan?: { stop: Stop };
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const photo = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop === undefined) return;
  s.plan = { stop };
  s.photos.push({ caption: `Boats ${s.photos.length}`, stop, also: stop, after: s.photos.at(0) });
});
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
const drop = handler<void, State>((_, s) => {
  const first = s.photos.at(0);
  if (first !== undefined) s.photos.remove(first);
});
export default pattern((s: PatternState<State>) => {
  READS
  return { [UI]: <main>
    <button onClick={add(s)}>Add</button>
    <button onClick={photo(s)}>Photo</button>
    <button onClick={remove(s)}>Remove</button>
    <button onClick={drop(s)}>Drop</button>
    <span>{s.photos.map((p) => p.caption).join(", ")}</span>
    <b>{reads.b}</b><i>{reads.i}</i><em>{reads.em}</em><strong>{reads.strong}</strong>
  </main> };
});"#;

/// A removal writes no row that refers to the removed one. A page and a search
/// index that only ask whether there is a reference follow it all the same.
#[tokio::test]
async fn a_filter_and_a_search_find_the_rows_whose_target_was_removed() {
    let reads = r#"
  const without = searchText(s.photos.filter((p) => p.also === undefined), "boats", { fields: (p) => [p.caption] });
  const same = searchText(s.photos.filter((p) => p.also === s.open), "boats", { fields: (p) => [p.caption] });
  const planned = searchText(s.photos.filter((p) => p.also === s.plan?.stop), "boats", { fields: (p) => [p.caption] });
  const plan = s.plan;
  const firm = plan === undefined ? 0
    : searchText(s.photos.filter((p) => p.also === plan.stop), "boats", { fields: (p) => [p.caption] }).length;
  const first = searchText(s.photos, "first", { fields: (p) => [p.after === undefined ? "first" : "later"] });
  const reads = {
    b: s.photos.filter((p) => p.also === undefined).length,
    i: without.length, em: `${same.length} ${planned.length} ${firm}`, strong: first.length,
  };"#;
    let compiled = compile(&PHOTOS.replace("READS", reads));
    let texts = |app: &Harness, viewer: usize| {
        let view = app.view(viewer);
        assert!(!view.refused, "{viewer}");
        ["b", "i", "em", "strong", "span"].map(|tag| view.one(tag).text.clone())
    };
    let signers = [1, 2];
    let mut app = Harness::install(compiled.clone(), &signers).await;
    for name in ["Add", "Photo", "Photo", "Photo"] {
        let done = app.fire(0, click(name)).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
    }
    let all = "Boats 0, Boats 1, Boats 2";
    for (button, shown) in [
        (None, ["0", "0", "0 3 3", "1", all]),
        // The plan has a required reference, which still names the removed row.
        (Some("Remove"), ["3", "3", "3 0 0", "1", all]),
        (Some("Drop"), ["2", "2", "2 0 0", "2", "Boats 1, Boats 2"]),
    ] {
        if let Some(name) = button {
            let done = app.fire(0, click(name)).await;
            assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
        }
        for viewer in 0..2 {
            assert_eq!(texts(&app, viewer), shown, "{button:?}, {viewer}");
        }
    }
    let app = app.restart(compiled, &signers).await;
    for viewer in 0..2 {
        assert_eq!(
            texts(&app, viewer),
            ["2", "2", "2 0 0", "2", "Boats 1, Boats 2"]
        );
    }
    app.shutdown().await;
}

/// The page reads nothing of the list whose row is removed, and only tests
/// whether single values refer to one. The browser evaluates such views.
#[tokio::test]
async fn a_page_follows_whether_a_single_value_still_refers_to_a_row() {
    let source = r#"import { type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
type State = {
  stops: Default<Stop[], []>;
  shared?: Stop;
  own?: PerUser<Stop>;
  open?: PerSession<Stop>;
  kept?: PerSession<Stop>;
  asked: Default<number, 0>;
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const choose = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  s.shared = stop;
  s.own = stop;
  s.open = stop;
});
const open = handler<void, State>((_, s) => { s.open = s.stops.at(0); });
const keep = handler<void, State>((_, s) => { s.kept = s.open; });
const next = handler<void, State>((_, s) => {
  s.shared = s.stops.at(1);
  s.open = s.stops.at(1);
});
const ask = handler<void, State>((_, s) => { s.asked += s.kept === undefined ? 1 : 10; });
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={choose(s)}>Choose</button>
  <button onClick={open(s)}>Open</button>
  <button onClick={keep(s)}>Keep</button>
  <button onClick={next(s)}>Next</button>
  <button onClick={ask(s)}>Ask</button>
  <button onClick={remove(s)}>Remove</button>
  <b>{s.shared === undefined ? "none" : "chosen"}</b>
  <i>{s.own === undefined ? "none" : "chosen"}</i>
  <em>{s.open === undefined ? "none" : "chosen"}</em>
  <strong>{s.kept === undefined ? "none" : "chosen"}</strong>
  <span>{s.asked}</span>
</main> }));"#;
    let (none, chosen) = ("none", "chosen");
    let texts = |app: &Harness, viewer: usize| {
        let view = app.view(viewer);
        assert!(!view.refused, "{viewer}");
        ["b", "i", "em"].map(|tag| view.one(tag).text.clone())
    };
    let compiled = compile(source);
    let signers = [1, 2];
    let mut app = Harness::install(compiled.clone(), &signers).await;
    for (viewer, button, shown) in [
        (0, "Add", [none; 3]),
        (0, "Choose", [chosen; 3]),
        (1, "Choose", [chosen; 3]),
        (0, "Remove", [none; 3]),
        (0, "Add", [none; 3]),
        (0, "Add", [none; 3]),
        (0, "Choose", [chosen; 3]),
    ] {
        let done = app.fire(viewer, click(button)).await;
        let committed = matches!(done.outcome, Some(Outcome::Committed { .. }));
        assert!(committed, "{button}, {viewer}");
        assert_eq!(texts(&app, viewer), shown, "{button}, {viewer}");
    }
    // The other page got all of it without an event of its own.
    assert_eq!(texts(&app, 1), [chosen, none, none]);

    // The page of an earlier build cannot read the names of the removed rows. It
    // still shows the references to them, and its buttons work.
    let older = app.join_older(2).await;
    assert_eq!(texts(&app, older), [chosen, chosen, none]);

    // The tab copies a reference from one of its values to another, and nothing
    // is sent. The value that it copied then gets another row.
    app.fire(1, click("Open")).await;
    let kept = app.fire(1, click("Keep")).await;
    assert!(kept.submission.event.is_none());
    app.fire(1, click("Next")).await;
    // The server does not know of the copy yet, so the tab goes on showing it. It
    // learns of it from the next event that carries it.
    app.fire(0, click("Remove")).await;
    assert_eq!(texts(&app, 0), [chosen, none, none]);
    assert_eq!(texts(&app, 1), [chosen, none, chosen]);
    assert_eq!(app.view(1).one("strong").text, chosen);
    // The second event carries the reference too, although it reads as absent.
    for asked in ["1", "2"] {
        app.fire(1, click("Ask")).await;
        assert_eq!(app.view(1).one("span").text, asked);
        assert_eq!(app.view(1).one("strong").text, none);
    }

    app.fire(0, click("Remove")).await;
    assert_eq!(texts(&app, 1), [none; 3]);
    assert_eq!(texts(&app, older), [chosen, chosen, none]);
    app.fire(older, click("Ask")).await;
    assert_eq!(app.view(older).one("span").text, "3");

    // CLIENT-7: a new session takes no value that names a row from the tab.
    app.reconnect(1).await;
    assert_eq!(texts(&app, 1), [none; 3]);
    assert_eq!(app.view(1).one("strong").text, none);

    // Pages that open after the removal show the same.
    let app = app.restart(compiled, &signers).await;
    for (viewer, &signer) in signers[..2].iter().enumerate() {
        assert_eq!(texts(&app, viewer), [none; 3], "{viewer}");
        first_drawing::check(&app.drawn(signer).await);
    }
    app.shutdown().await;
}

/// Only the rows of another list name the removed row, and no value of the tab
/// changes.
#[tokio::test]
async fn a_page_follows_whether_the_rows_of_a_list_still_refer_to_a_row() {
    let source = r#"import { type Default, handler, pattern, type PatternState, type PerSession, searchText, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Link { stop?: Stop; note: string }
type State = {
  stops: Default<Stop[], []>;
  links: Default<Link[], []>;
  open?: PerSession<Stop>;
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const link = handler<void, State>((_, s) => { s.links.push({ stop: s.stops.at(0), note: "boat" }); });
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={link(s)}>Link</button>
  <button onClick={remove(s)}>Remove</button>
  <b>{s.links.filter((l) => l.stop !== undefined).length}</b>
  <i>{s.open === undefined ? "none" : "chosen"}</i>
  <em>{searchText(s.links.filter((l) => l.stop !== undefined), "boat", { fields: (l) => [l.note] }).length}</em>
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for (button, linked) in [("Add", "0"), ("Link", "1"), ("Link", "2"), ("Remove", "0")] {
        let done = app.fire(0, click(button)).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
        for viewer in 0..2 {
            let view = app.view(viewer);
            assert!(!view.refused, "{button}, {viewer}");
            assert_eq!(view.one("b").text, linked, "{button}, {viewer}");
            assert_eq!(view.one("i").text, "none", "{button}, {viewer}");
            assert_eq!(view.one("em").text, linked, "{button}, {viewer}");
        }
    }
    app.shutdown().await;
}

/// The index of the search does not know that the row is gone, so the search
/// reads the list, which has more rows than an array can hold.
#[tokio::test]
async fn a_search_for_rows_with_a_reference_reads_a_long_list() {
    let source = r#"import { type Default, handler, pattern, type PatternState, searchText, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
interface Link { stop?: Stop; note: string }
type State = {
  stops: Default<Stop[], []>;
  links: Default<Link[], []>;
  chosen?: Stop;
};
const add = handler<void, State>((_, s) => {
  s.stops.push({ name: "Harbor" });
  s.chosen = s.stops.at(0);
});
const link = handler<void, State>((_, s) => {
  for (let n = 0; n < 1000; n += 1) s.links.push({ stop: s.stops.at(0), note: "boat" });
});
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={link(s)}>Link</button>
  <button onClick={remove(s)}>Remove</button>
  <ul>{searchText(s.links.filter((l) => FILTER), "boat", { fields: (l) => [l.note] }).slice(0, 2).map((hit) => <li>{hit.row.note}</li>)}</ul>
</main> }));"#;
    let source = source.replace("FILTER", "l.stop !== undefined");
    let mut app = Harness::install(compile(&source), &[1]).await;
    app.fire(0, click("Add")).await;
    for _ in 0..5 {
        let done = app.fire(0, click("Link")).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
    }
    assert!(!app.view(0).refused);
    assert_eq!(app.view(0).all("li").count(), 2);
    app.fire(0, click("Remove")).await;
    assert!(!app.view(0).refused);
    assert_eq!(app.view(0).all("li").count(), 0);
    app.shutdown().await;
}

/// A required reference has no absent value, so a filter that reads through it
/// fails like any other filter that fails (VIEW-79). Only its own list ends.
#[tokio::test]
async fn a_filter_that_reads_through_a_removed_row_ends_only_its_own_list() {
    let reads = r#"const reads = {
    b: s.photos.filter((p) => p.stop.name !== "Market").length, i: s.photos.length, em: "", strong: "",
  };"#;
    let compiled = compile(&PHOTOS.replace("READS", reads));
    let mut app = Harness::install(compiled, &[1, 2]).await;
    for (button, shown) in [
        ("Add", ["0", "0", ""]),
        ("Photo", ["1", "1", "Boats 0"]),
        ("Remove", ["", "1", "Boats 0"]),
        ("Add", ["", "1", "Boats 0"]),
        ("Drop", ["0", "0", ""]),
    ] {
        let done = app.fire(0, click(button)).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
        for viewer in 0..2 {
            let view = app.view(viewer);
            assert!(!view.refused, "{button}, {viewer}");
            let texts = ["b", "i", "span"].map(|tag| view.one(tag).text.clone());
            assert_eq!(texts, shown, "{button}, {viewer}");
        }
    }
    app.shutdown().await;
}

/// A tab keeps a record with a required reference. The field of the reference
/// cannot be absent, so the page and a handler test for it.
#[tokio::test]
async fn a_handler_tests_whether_a_row_that_its_tab_refers_to_is_gone() {
    let source = r#"import { type Default, handler, isUnavailable, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Stop { name: string }
type State = {
  stops: Default<Stop[], []>;
  report: Default<string, "">;
  plan?: PerSession<{ stop: Stop; note: string }>;
};
const add = handler<void, State>((_, s) => { s.stops.push({ name: "Harbor" }); });
const choose = handler<void, State>((_, s) => {
  for (const stop of s.stops) s.plan = { stop, note: "Boats" };
});
const report = handler<void, State>((_, s) => {
  if (s.plan === undefined) return;
  s.report = s.plan.note + ": " + (isUnavailable(s.plan.stop.name) ? "gone" : s.plan.stop.name);
});
const remove = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  <button onClick={choose(s)}>Choose</button>
  <button onClick={report(s)}>Report</button>
  <button onClick={remove(s)}>Remove</button>
  <p>{s.plan ? isUnavailable(s.plan.stop.name) ? "gone" : s.plan.stop.name : "none"}</p>
  <b>{s.report}</b>
</main> }));"#;
    // Two windows of one person, and a second person.
    let mut app = Harness::install(compile(source), &[1, 1, 2]).await;
    app.fire(0, click("Add")).await;
    for viewer in 0..3 {
        app.fire(viewer, click("Choose")).await;
        assert_eq!(app.view(viewer).one("p").text, "Harbor");
    }
    for (button, name) in [("Report", "Harbor"), ("Remove", "gone")] {
        let done = app.fire(0, click(button)).await;
        assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
        for viewer in 0..3 {
            assert_eq!(app.view(viewer).one("p").text, name);
            assert_eq!(app.view(viewer).one("b").text, "Boats: Harbor");
        }
    }
    for viewer in 0..3 {
        let done = app.fire(viewer, click("Report")).await;
        let outcome = done.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{viewer}: {outcome:?}"
        );
        assert_eq!(app.view(viewer).one("b").text, "Boats: gone");
        app.fire(viewer, click("Add")).await;
        app.fire(viewer, click("Choose")).await;
        app.fire(viewer, click("Report")).await;
        assert_eq!(app.view(viewer).one("b").text, "Boats: Harbor");
        app.fire(viewer, click("Remove")).await;
        assert_eq!(app.view(viewer).one("p").text, "gone");
    }
    app.shutdown().await;
}

/// What a page shows in the place of a list that could not be computed.
const FAILED_LIST: &str = "This list is not available.";

// VIEW-79. A list whose filter fails takes only itself away. It is not an empty
// list, and it comes back when its filter has a value again.
#[tokio::test]
async fn a_list_that_fails_leaves_the_rest_of_the_page() {
    let source = r#"import { type Default, handler, isUnavailable, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
type State = { orders: Default<Order[], []>; least: Default<number, 0> };
const priced = (n: number): number => { if (n < 0) throw new Error("negative"); return n * 2; };
const add = handler<void, State>((_, s) => { s.orders.push({ name: "Rye", loaves: 3 }); });
const lower = handler<void, State>((_, s) => { s.least = -1; });
const raise = handler<void, State>((_, s) => { s.least = 1; });
const top = handler<void, State>((_, s) => { s.least = 5; });
export default pattern((s: PatternState<State>) => {
  const least = priced(s.least);
  return { [UI]: <main>
    <button onClick={add(s)}>Add</button><button onClick={lower(s)}>Lower</button><button onClick={raise(s)}>Raise</button><button onClick={top(s)}>Top</button>
    <span>{s.least}</span>
    <ol>{s.orders.map((o) => <li>{o.name}</li>)}</ol>
    <ul>{s.orders.filter((o) => o.loaves > least).map((o) => <i>{o.name}</i>)}</ul>
    {isUnavailable(least) ? <b>Check the amount</b> : <b>Fine</b>}
  </main> };
});"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for (press, least, shown, guard) in [
        ("Add", "0", "Rye", "Fine"),
        ("Lower", "-1", FAILED_LIST, "Check the amount"),
        ("Raise", "1", "Rye", "Fine"),
        ("Lower", "-1", FAILED_LIST, "Check the amount"),
        ("Top", "5", "", "Fine"),
    ] {
        let pressed = app.fire(0, click(press)).await;
        assert!(
            matches!(pressed.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            pressed.outcome
        );
        for viewer in 0..2 {
            let view = app.view(viewer);
            assert!(!view.refused, "{press}");
            assert_eq!(view.one("span").text, least, "{press}");
            assert_eq!(view.one("li").text, "Rye", "{press}");
            assert_eq!(view.one("ul").text, shown, "{press}");
            assert_eq!(view.all("i").count(), usize::from(shown == "Rye"));
            assert_eq!(view.one("b").text, guard, "{press}");
        }
    }
    app.shutdown().await;
}

// VIEW-79. The order and the number of rows can fail as a filter can, and one
// new row can make a filter fail.
#[tokio::test]
async fn an_order_a_count_and_a_new_row_can_make_a_list_fail() {
    let source = r#"import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
type State = { orders: Default<Order[], []>; least: Default<number, 1> };
const priced = (n: number): number => { if (n < 0) throw new Error("negative"); return n * 2; };
const add = handler<void, State>((_, s) => { s.orders.push({ name: "Rye", loaves: 3 }); });
const wrong = handler<void, State>((_, s) => { s.orders.push({ name: "Oat", loaves: -3 }); });
const lower = handler<void, State>((_, s) => { s.least = -1; });
const raise = handler<void, State>((_, s) => { s.least = 1; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={wrong(s)}>Wrong</button><button onClick={lower(s)}>Lower</button><button onClick={raise(s)}>Raise</button>
  <ol>{s.orders.map((o) => <li>{o.name}</li>)}</ol>
  <ul>{s.orders.slice(0, priced(s.least)).map((o) => <i>{o.name}</i>)}</ul>
  <section>{s.orders.toSorted((a, b) => priced(a.loaves) - priced(b.loaves)).map((o) => <b>{o.name}</b>)}</section>
  <article>{s.orders.filter((o) => priced(o.loaves) > 0).map((o) => <p>{o.name}</p>)}</article>
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    for (press, all, counted, ordered, filtered) in [
        ("Add", "Rye", "Rye", "Rye", "Rye"),
        ("Lower", "Rye", FAILED_LIST, "Rye", "Rye"),
        ("Raise", "Rye", "Rye", "Rye", "Rye"),
        ("Wrong", "RyeOat", "RyeOat", FAILED_LIST, FAILED_LIST),
    ] {
        let pressed = app.fire(0, click(press)).await;
        assert!(
            matches!(pressed.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            pressed.outcome
        );
        for viewer in 0..2 {
            let view = app.view(viewer);
            assert!(!view.refused, "{press}");
            assert_eq!(view.one("ol").text, all, "{press}");
            assert_eq!(view.one("ul").text, counted, "{press}");
            assert_eq!(view.one("section").text, ordered, "{press}");
            assert_eq!(view.one("article").text, filtered, "{press}");
        }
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

const APPROVALS: &str = r#"
import { handler, pattern, UI, type Default, type PatternState } from "@commonfabric/pattern-language";
interface Request { title: Default<string, ""> }
interface State { requests: Default<Request[], []>; approved: Default<string, ""> }
const add = handler<{ title: string }, State>(({ title }, s) => { s.requests.push({ title }); });
const approve = handler<{ item: Request }, State>(({ item }, s) => {
  s.approved = s.approved + item.title;
  s.requests.remove(item);
});
export const Approvals = pattern((s: PatternState<State>) => {
  const next = s.requests.at(0);
  const bound = add(s);
  const yes = approve(s);
  return { [UI]: <div>
    <button type="button" onClick={() => bound({ title: "A" })}>Add A</button>
    <button type="button" onClick={() => bound({ title: "B" })}>Add B</button>
    {next === undefined ? null
      : <button type="button" onClick={() => yes({ item: next })}>Approve {next.title}</button>}
    <ul>{s.requests.map((item) => <li>{item.title}</li>)}</ul>
    <span>{s.approved}</span>
  </div> };
});
"#;

/// The first click moves the button to the next request, which nobody has seen
/// when the second click is made. So the second click names the first request
/// again, and the server finds that it is gone.
#[tokio::test]
async fn a_double_click_on_the_next_request_does_not_approve_the_one_after_it() {
    for settled in [false, true] {
        let mut app = Harness::install(compile(APPROVALS), &[1]).await;
        for name in ["Add A", "Add B"] {
            app.fire(0, click(name)).await;
        }
        let texts = |app: &Harness, tag: &str| {
            let elements = app.view(0).all(tag);
            elements.map(|el| el.text.clone()).collect::<Vec<_>>()
        };
        let second = app.make(0, click("Approve A"));
        let first = app.submit(0, click("Approve A"));
        let (first, second) = if settled {
            let first = app.settle(first).await;
            assert_eq!(texts(&app, "li"), ["B"]);
            (first, app.submit_made(second))
        } else {
            let second = app.submit_made(second);
            (app.settle(first).await, second)
        };
        assert!(matches!(first.outcome, Some(Outcome::Committed { .. })));
        let outcome = app.settle(second).await.outcome;
        assert_eq!(texts(&app, "li"), ["B"], "{settled} {outcome:?}");
        assert_eq!(app.view(0).one("span").text, "A", "{settled} {outcome:?}");
        assert!(
            !matches!(outcome, Some(Outcome::Committed { .. })),
            "{settled} {outcome:?}"
        );
        assert!(app.view(0).all("button").any(|el| el.text == "Approve B"));
        app.shutdown().await;
    }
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
    let note = app.watch_provider("Note", 2).await;
    assert_eq!(app.view(note).one("strong").text, "Note");
    assert_eq!(app.view(1).one("nav").text, "NotePoll");
    assert!(matches!(
        app.fire(1, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    app.reload(0).await;
    assert_eq!(app.view(0).one("h1").text, "Gallery");
    assert_eq!(app.view(note).one("strong").text, "Pinned");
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
            reason: Reason::new(ReasonClass::Role(Role::Owner))
        })
    );
    let note = app.watch_provider("Note", 2).await;
    assert_eq!(app.view(note).one("strong").text, "Note");
    assert_eq!(app.view(1).one("nav").text, "NotePoll");
    assert!(matches!(
        app.fire(0, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    assert_eq!(app.view(note).one("strong").text, "Pinned");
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

/// The page and an instance on it store one typed text in a single event, each
/// under a label that the space does not have yet. Both sort by the text, so its
/// label also decides that of an index.
#[tokio::test]
async fn a_typed_text_is_stored_by_the_page_and_by_a_member_in_one_event() {
    const SHELVES: &str = r#"
import {handler,pattern,UI,type Confidential,type Default,type InstanceRef,type Members,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"READER"}];
type Lines = Confidential<Default<{text: string}[], []>, Reader>;
type Kept = {lines: Lines};
const keep = handler<{value: string}, Kept>((e, s) => { s.lines.push({text: e.value}); });
export const Shelf = pattern((s: PatternState<Kept>) => ({
  title: "Shelf", keep: keep(s),
  [UI]: <ul>{s.lines.toSorted((a, b) => a.text < b.text ? -1 : a.text > b.text ? 1 : 0)
    .map((line) => <li>{line.text}</li>)}</ul>,
}));
interface Keeper {title: string; keep: Verb<{value: string}>}
const Adapter = pattern((s: PatternState<{item: InstanceRef<Keeper>}>) => ({[UI]: <div>{s.item}</div>}));
export const Gallery = pattern((_: PatternState<{}>) => {
  const shelf = Shelf({});
  return {[UI]: <Adapter item={shelf}/>};
});
type State = {
  items: Members<Keeper>;
  cards: Default<{name: string}[], []>;
  draft: Default<string, "">;
  sent: Lines;
};
const type = handler<{value: string}, Pick<State, "draft">>((e, s) => { s.draft = e.value; });
const send = handler<{item: InstanceRef<Keeper>}, Pick<State, "draft" | "sent">>(({item}, s) => {
  s.sent.push({text: s.draft});
  item.keep({value: s.draft});
});
export default pattern((s: PatternState<State>) => {
  const pass = send(s);
  return {[UI]: <div>
    {s.cards.map((card) => <i>{card.name}</i>)}
    <cf-input value={s.draft} oncf-input={type(s)}/>
    {s.sent.toSorted((a, b) => a.text < b.text ? -1 : a.text > b.text ? 1 : 0)
      .map((line) => <p>{line.text}</p>)}
    {s.items.map((item) => <div>{item}<button type="button" onClick={() => pass({item})}>Send</button></div>)}
  </div>};
});
"#;
    let source = SHELVES.replace("READER", socket::key(1).did().as_ref());
    let mut app = Harness::members(compile(&source), &[1], None).await;
    let typed = on("cf-input", "cf-input", json!({"value": "typed"}));
    for gesture in [typed, click("Send")] {
        let outcome = app.fire(0, gesture).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{outcome:?}"
        );
    }
    app.reload(0).await;
    assert_eq!(app.view(0).one("p").text, "typed");
    // The shelf's own page shows its private rows.
    let shelf = app.watch_provider("Shelf", 1).await;
    assert_eq!(app.view(shelf).one("li").text, "typed");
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
    let writer = app.watch_provider("Note", 1).await;
    let reader = app.watch_provider("Note", 2).await;
    let shown = |app: &Harness, viewer| {
        let view = app.view(viewer);
        (view.one("b").text.clone(), view.one("em").text.clone())
    };
    let row = |saved: &str, mark: &str| (saved.to_owned(), mark.to_owned());
    assert_eq!(shown(&app, reader), row("Nothing saved", "No mark"));
    for (button, own) in [("Save", "No mark"), ("Mark", "Marked")] {
        let result = app.fire(writer, click(button)).await;
        assert!(
            matches!(result.outcome, Some(Outcome::Committed { .. })),
            "{:?}",
            result.outcome
        );
        assert_eq!(shown(&app, writer), row("Shared", own));
        assert_eq!(shown(&app, reader), row("Shared", "No mark"));
    }
    let reader = app.watch_provider("Note", 2).await;
    assert_eq!(shown(&app, reader), row("Shared", "No mark"));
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
    let writer = app.watch_provider("Note", 1).await;
    let reader = app.watch_provider("Note", 2).await;
    let second = app.watch_provider("Note", 1).await;
    assert_eq!(app.view(reader).one("p").text, "Nothing saved");
    let typed = app.fire(writer, edit("Milk")).await;
    assert!(typed.submission.event.is_none());
    assert_eq!(app.view(writer).one("em").text, "Milk");
    for stored in ["Milk", "No draft"] {
        let saved = app.fire(writer, click("Save")).await;
        assert!(
            matches!(saved.outcome, Some(Outcome::Committed { .. })),
            "{stored}: {:?}",
            saved.outcome
        );
        assert_eq!(app.view(writer).one("em").text, "Nothing typed");
        for other in [reader, second] {
            assert_eq!(app.view(other).one("p").text, stored);
            assert_eq!(app.view(other).one("em").text, "Nothing typed");
        }
    }
    app.shutdown().await;
}

async fn mounted_members() -> Harness {
    let app = Harness::members(compile(MEMBERS), &[1, 2], None).await;
    assert_eq!(app.view(1).one("nav").text, "NotePoll");
    app
}

#[tokio::test]
async fn member_links_follow_the_selected_provider_across_viewers() {
    let source = MEMBERS.replace(
        r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
        r#"<a href="https://example.com">{s.pinned ? "Pinned" : "Note"}</a>"#,
    );
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    let first = app.watch_provider("Note", 1).await;
    let second = app.watch_provider("Note", 2).await;
    assert_eq!(app.view(first).one("a").text, "Note");
    assert!(matches!(
        app.fire(1, click("Note")).await.outcome,
        Some(Outcome::Committed { .. })
    ));
    for i in [first, second] {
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
            assert_eq!(app.view(i).one("nav").text, "NotePoll");
        }
        app.reload(1).await;
        assert_eq!(app.view(1).one("nav").text, "NotePoll");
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
    assert_eq!(app.view(0).one("nav").text, "NotePoll");
    app.reload(0).await;
    assert_eq!(app.view(0).one("nav").text, "NotePoll");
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
    for (viewer, expected) in [(0, "Pinned"), (1, "Note")] {
        let note = app.watch_provider("Note", viewer as u8 + 1).await;
        assert_eq!(app.view(note).one("strong").text, expected);
        app.reload(viewer).await;
        assert_eq!(app.view(viewer).one("nav").text, "NotePoll");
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
    let note = app.provider("Note");
    assert!(matches!(
        app.open_part(note, 2).await,
        Err(commonfabric_core_server::protocol::Refusal::NotFound)
    ));
    let other = app.watch_provider("Note", 1).await;
    assert_eq!(app.view(other).one("button").text, "Pinned");
    for viewer in 0..2 {
        app.reload(viewer).await;
        assert_eq!(app.view(viewer).one("nav").text, "NotePoll");
    }
    assert_eq!(app.times_received(1, "Pinned"), 0);
    app.shutdown().await;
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
    Session,
    Template,
    Rename,
    Input,
}

async fn reviewed_commit(case: Reception) {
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
    use commonfabric_core_ir::bundle::content_hash;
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
    let source = r#"import {pattern,handler,UI,type PatternState,type Default,type Cfc,type CurrentPrincipal,type TrustedActionWrite} from "@commonfabric/pattern-language";
        type State={title:Default<string,"Room">; notes:TrustedActionWrite<{text:string}[],typeof save,"Save","Room">;saved:Cfc<TrustedActionWrite<Default<string,"">,typeof save,"Save","Room">,{ownerPrincipal:CurrentPrincipal}>};
        const save=handler<{},State>((_,s)=>{s.saved="saved";s.notes.push({text:"one"});});
        export default pattern((s:PatternState<State>)=>({save:save(s),saved:s.saved,[UI]:<div>{s.title}<button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} onClick={save(s)}>Save</button></div>}));"#;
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
    let template = hex(&commonfabric_core_ir::plan::template_hash(
        plan.templates.values().next().unwrap(),
    )
    .unwrap());
    let action = "0";
    let binding = export.handler.0;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("public")).unwrap();
    if session {
        use commonfabric_core_ir::plan::Scope;
        use commonfabric_core_server::{exec_core::Bootstrap, http::PlanAssets};

        assert!(
            plan.relations
                .values()
                .any(|r| r.scope == Scope::PerSession)
        );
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
    let signed = if component {
        json!({"detail":"saved"})
    } else {
        json!({})
    };
    for restart in [false, true] {
        let settings = serde_json::from_value(json!({"max_unspent_reviews":2})).unwrap();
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
            {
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
                let mounted = n != 12;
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
                    statement: vec![],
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
            let request = request
                .encode_template(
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
                .unwrap();
            let owner = hex(&instance);
            let digest = hex(&content_hash(br#"[["0","Room"]]"#));
            let nonce = Nonce::decode(&exchange(&mut ws, request.clone()).await)
                .unwrap()
                .nonce;
            let spare = Nonce::decode(&exchange(&mut ws, request.clone()).await)
                .unwrap()
                .nonce;
            assert_ne!(spare, nonce);
            {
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
            {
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
            {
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
    for (question, status) in [("Hello", "MissingService"), ("", "idle")] {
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
        assert_eq!(app.view(0).one("p").text, "MissingService");
    }
    assert_eq!(app.view(1).one("p").text, "MissingService");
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
) -> DemandServer {
    install_source(root, source, compiled);
    serve_requests(root, compiled, name).await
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
    let links: Vec<_> = compiled
        .links
        .iter()
        .map(|link| decode_executable(&link.plan_bytes).unwrap())
        .collect();
    let mut plans: Vec<_> = compiled
        .links
        .iter()
        .zip(&links)
        .map(|(link, plan)| SourcePlan {
            plan,
            entry: &files.entry,
            export: link.root.strip_prefix("entry#").unwrap_or(&link.root),
            debug: None,
        })
        .collect();
    plans.push(SourcePlan {
        plan: &plan,
        entry: &files.entry,
        export: "default",
        debug: None,
    });
    store
        .install_plans_with_source(&plans, &files.record("compiler-1").unwrap(), Some(&files))
        .unwrap();
    store.park().unwrap();
}

/// Serves an installed pattern whose requests go to the returned listener.
async fn serve_requests(
    root: &std::path::Path,
    compiled: &CompiledPlan,
    name: &str,
) -> DemandServer {
    use commonfabric_core_exec::outbox::derived::Site;
    use commonfabric_core_ir::plan::PlanHash;
    use commonfabric_core_server::launch;
    use commonfabric_core_store::binding::Store;
    use commonfabric_core_verify::InstalledPlan;
    use tokio::net::TcpListener;

    std::fs::create_dir_all(root.join("public")).unwrap();
    let store = Store::open(installed::path(root, 7)).unwrap();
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
    let mut sites = vec![];
    for plan in &plans {
        let verified = plan.verified();
        let mut rules = verified.executable().rules.iter();
        let Some((&rule, _)) =
            rules.find(|(_, rule)| matches!(rule.trigger, RuleTrigger::Demand { .. }))
        else {
            continue;
        };
        sites.push(Site::from_plan(&verified, instance, rule, name).unwrap());
    }
    store.park().unwrap();
    let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", service.local_addr().unwrap());
    let mut config = match name {
        "model" => json!({"kind":"model", "models":["small"]}),
        _ => json!({
            "kind":"http", "recipient":"deployment", "response_headers":["Link","Retry-After"]
        }),
    };
    config["address"] = json!(format!("{origin}/"));
    config["credential_file"] = json!("http.json");
    config["limits"] = json!({"max_response_bytes":4096});
    connectors::credential(root, "http.json", &origin, "test-token");
    let config = json!({(name):config});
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
    let served = serve_demand(dir.path(), source, &compiled, "http").await;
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
    } = serve_demand(dir.path(), source, &compiled, "model").await;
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
                    at: None,
                },
                action: Action::Snapshot,
            };
            browser
                .send(Message::Binary(request.encode().unwrap().into()))
                .await
                .unwrap();
            let bytes = browser.next().await.unwrap().unwrap().into_data();
            assert_eq!(
                *Delivery::decode(&bytes).unwrap()[0].update,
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
        let question = connectors::question("hello");
        while !request.ends_with(&question) {
            assert!(request.len() < 4096);
            assert!(stream.read_buf(&mut request).await.unwrap() > 0);
        }
        assert!(request.starts_with(b"POST / HTTP/1.1"));
        stream.write_all(&connectors::answer("done")).await.unwrap();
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
            let question = loop {
                assert!(request.len() < 4096);
                assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                let body = request.iter().position(|&b| b == b'{');
                let body = body.map(|start| serde_json::from_slice(&request[start..]));
                if let Some(Ok::<serde_json::Value, _>(body)) = body {
                    break body;
                }
            };
            let prompt = question["messages"][0]["content"].as_str().unwrap();
            let prompt = prompt.to_owned();
            prompts.lock().unwrap().push(prompt.clone());
            if prompt == "slow" {
                release.notified().await;
            }
            let answer = match prompt.as_str() {
                "fails" => b"HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n".to_vec(),
                _ => connectors::answer(&format!("<{prompt}>")),
            };
            stream.write_all(&answer).await.unwrap();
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

/// Both pages are computed before either request is sent. The request that is
/// sent second counts the first one, because visitors count as one person.
#[tokio::test]
async fn the_requests_of_all_visitors_count_toward_one_rate() {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::protocol::ServerMessage;
    use commonfabric_core_store::{
        binding::Store,
        members::{Role, Subject},
        schema::Value,
    };
    use futures_util::SinkExt;
    use std::collections::BTreeSet;
    use tokio_tungstenite::tungstenite::Message;

    let source = r#"
import {generateText,handler,pattern,UI,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {people: Default<number, 0>; ready: Default<boolean, false>; name: PerUser<Default<string, "">>};
const step = handler<void, State>((_, s) => {
  if (s.name === "") {
    s.people = s.people + 1;
    s.name = `person ${s.people}`;
  } else {
    s.ready = true;
  }
});
export default pattern((s: PatternState<State>) => {
  const reply = generateText({prompt: s.ready ? s.name : "", maxRequests: 1});
  return {
    step: step(s),
    [UI]: <div>
      <button onClick={step(s)}>Step</button>
      <p>{reply.pending ? "pending" : reply.error ?? reply.result ?? "idle"}</p>
    </div>
  };
});
"#;
    let compiled = compile(source);
    let dir = tempfile::tempdir().unwrap();
    install_source(dir.path(), source, &compiled);
    Store::open(installed::path(dir.path(), 7))
        .unwrap()
        .set_member(Subject::Everyone, Some(Role::Writer))
        .unwrap();
    let server = serve_requests(dir.path(), &compiled, "model").await;
    let prompts = Default::default();
    let service = tokio::spawn(answer_prompts(server.service, prompts, Default::default()));
    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    let mut browsers = vec![];
    for signer in [2, 3] {
        let address = server.ready.address;
        let (browser, _) = socket::connect_view(address, 7, hash, signer, false, ui).await;
        browsers.push(browser);
    }
    // Each person takes a name, and then the first one lets both pages ask.
    for (click, person) in [(1, 0), (2, 1), (3, 0)] {
        let browser = &mut browsers[person];
        let mut event = socket::browser_event(browser, 7, hash, &[click; 32]);
        event.handler = HandlerId(lock.handlers.active["entry#step"]);
        event.arguments.clear();
        let event = Message::Binary(Core::encode_event(&event).unwrap().into());
        browser.send(event).await.unwrap();
        loop {
            let ServerMessage::Frame(frame) = socket::receive(browser).await else {
                panic!("Expected an update")
            };
            if !frame.outcomes.is_empty() {
                break;
            }
        }
    }
    for (browser, answer) in browsers.iter_mut().zip(["<person 1>", "<person 2>"]) {
        loop {
            let ServerMessage::Frame(frame) = socket::receive(browser).await else {
                panic!("Expected an update")
            };
            if frame.deltas.iter().any(|d| has_text(&d.delta, answer)) {
                break;
            }
        }
    }
    drop(browsers);
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();
    service.abort();
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let mut rows = store.reader().unwrap();
    let requests = rows
        .read(|s| s.scan_relation(server.site.relation))
        .unwrap();
    let seconds = requests.iter().map(|row| match row.fields[&6] {
        Value::Int(start) => start / 1000,
        _ => panic!("missing start"),
    });
    assert_eq!(seconds.collect::<BTreeSet<_>>().len(), 2);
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
    } = serve_demand(dir.path(), &source, &compiled, "model").await;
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

/// Each control character of the long text takes six bytes in the request. The
/// request has 1,020,000 bytes, which a page can compute and its rule cannot store.
const LONG_REQUEST: &str = r#"import { type Default, generateText, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State = { asks: Default<{ text: string }[], []> };
const fill = handler<void, State>((_, s) => {
  for (const text of ["one", "\u0001".repeat(170000), "two"]) s.asks.push({ text });
});
const shorten = handler<void, State>((_, s) => {
  const long = s.asks.find(ask => ask.text.length > 10);
  if (long !== undefined) long.text = "short";
});
export default pattern((s: PatternState<State>) => ({
  fill: fill(s),
  shorten: shorten(s),
  [UI]: <div>
    <button onClick={fill(s)}>Fill</button>
    <button onClick={shorten(s)}>Shorten</button>
    {s.asks.map(ask => {
      const answer = generateText({ prompt: ask.text, maxRequests: 2 });
      return <p>{answer.pending ? "waiting" : answer.error ?? answer.result}</p>;
    })}
  </div>,
}));"#;

/// The page reads an error, and not "pending" for good. It asks again when the
/// text changes. The other rows get their answers.
#[tokio::test]
async fn a_request_that_its_rule_cannot_store_reads_as_an_error() {
    exercise_long_request(LONG_REQUEST, &compile(LONG_REQUEST)).await;
}

/// A small request can cost the rule too much to compute. The page with an
/// editor gets the error through the queue when the rule reports the failure.
#[tokio::test]
async fn a_page_with_an_editor_reads_the_error_of_an_unsent_request() {
    use commonfabric_core_ir::plan::{encode_executable, executable_hash};

    let mut source = LONG_REQUEST.to_owned();
    for (from, to) in [
        (r#""\u0001".repeat(170000)"#, r#""very long text""#),
        (
            "prompt: ask.text, maxRequests: 2",
            "prompt: ask.text.length > 10 ? ask.text.repeat(2000).slice(0, 1) : ask.text, maxRequests: 3",
        ),
        ("import { ", "import { type Text, "),
        (
            "type State = { ",
            r#"type State = { body: Default<Text, "abc">; "#,
        ),
        ("<div>", "<div><cf-code-editor $value={s.body}/>"),
    ] {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source = source.replace(from, to);
    }
    // Repeating the text costs 28,000 units, but the prompt has one byte.
    let mut compiled = compile(&source);
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    let rule = plan
        .rules
        .values_mut()
        .find(|rule| matches!(rule.trigger, RuleTrigger::Demand { .. }))
        .unwrap();
    rule.budget.fuel = 10_000;
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    exercise_long_request(&source, &compiled).await;
}

async fn exercise_long_request(source: &str, compiled: &CompiledPlan) {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::{launch, protocol::ServerMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        ..
    } = serve_demand(dir.path(), source, compiled, "model").await;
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
    let (mut browser, _) = socket::connect_view(addr, 7, hash, 1, false, ui).await;
    for (click, name, mut texts) in [
        (1, "fill", vec!["<one>", "Unsent", "<two>"]),
        (2, "shorten", vec!["<short>"]),
    ] {
        let mut event = socket::browser_event(&browser, 7, hash, &[click; 32]);
        event.handler = HandlerId(lock.handlers.active[&format!("entry#{name}")]);
        event.arguments.clear();
        let event = Message::Binary(Core::encode_event(&event).unwrap().into());
        browser.send(event).await.unwrap();
        while !texts.is_empty() {
            let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
                panic!("Expected an update with {texts:?}")
            };
            // The long request must leave room for both short ones.
            if click == 1 {
                assert!(!frame.deltas.iter().any(|d| has_text(&d.delta, "Budget")));
            }
            texts.retain(|text| !frame.deltas.iter().any(|d| has_text(&d.delta, text)));
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    service.abort();
    let mut prompts = prompts.lock().unwrap().clone();
    prompts.sort();
    assert_eq!(prompts, ["one", "short", "two"]);
}

/// Runs a verb from a connection that has ended its only subscription.
async fn run_verb(addr: std::net::SocketAddr, compiled: &CompiledPlan, name: &str, nonce: u8) {
    run_verb_as(addr, compiled, name, nonce, 1).await;
}

async fn run_verb_as(
    addr: std::net::SocketAddr,
    compiled: &CompiledPlan,
    name: &str,
    nonce: u8,
    signer: u8,
) {
    use commonfabric_core_abi::Core;
    use commonfabric_core_ir::plan::{HandlerId, PlanHash};
    use commonfabric_core_server::protocol::{ClientMessage, ServerMessage, UnsubscribeMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let hash = PlanHash(compiled.plan_hash);
    let lock = &compiled.updated_lock;
    let ui = lock.views.active[&format!("{}.[UI]", compiled.root)];
    let (mut browser, first) = socket::connect_view(addr, 7, hash, signer, false, ui).await;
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
    } = serve_demand(dir.path(), &source, &compiled, "model").await;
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

/// EFFECT-86. All rows ask with the same prompt, so only the keys tell their
/// requests apart.
#[tokio::test]
async fn a_changed_key_asks_again_for_its_own_row_only() {
    // Two rows share a text, and the reference of the row tells them apart.
    for (key, counts) in [
        ("review.text", [2, 3, 4]),
        ("{of: review, text: review.text}", [3, 4, 5]),
    ] {
        keyed_requests(key, counts).await;
    }
}

/// Asks for three rows with the key, edits the text of one and adds a row.
/// `counts` has the number of requests after each step.
async fn keyed_requests(key: &str, counts: [usize; 3]) {
    use commonfabric_core_server::launch;

    let texts = ["slow", "same", "same"].map(String::from);
    let request = format!(r#"{{prompt: "topic", key: {key}}}"#);
    let keyed = STORE_TOPICS.replace("{prompt: review.text}", &request);
    let source = reviews(&texts, &keyed);
    let compiled = compile(&source);
    let dir = tempfile::tempdir().unwrap();
    let DemandServer {
        ready,
        task,
        service,
        site,
        ..
    } = serve_demand(dir.path(), &source, &compiled, "model").await;
    let launch::Ready {
        address: addr,
        stop,
        ..
    } = ready;
    let prompts = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
    let service = tokio::spawn(answer_prompts(service, prompts.clone(), Default::default()));
    for (nonce, (verb, count)) in (1..).zip(["fill", "edit", "fill"].into_iter().zip(counts)) {
        run_verb(addr, &compiled, verb, nonce).await;
        wait_for_prompts(&prompts, count).await;
        wait_for_texts(addr, &compiled, &["<topic>".into()]).await;
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    service.abort();
    assert_eq!(*prompts.lock().unwrap(), vec!["topic"; counts[2]]);
    let commits = [counts[0], counts[1] - counts[0], counts[2] - counts[1]];
    assert_eq!(request_commits(dir.path(), &site), commits);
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
    } = serve_demand(dir.path(), &source, &compiled, "model").await;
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
    } = serve_requests(dir.path(), &compiled, "model").await;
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

    use commonfabric_core_server::protocol::{Refusal, ServerMessage};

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
    let view = first.updated_lock.views.active[&format!("{}.answer", first.root)];

    let server = serve_requests(dir.path(), &first, "model").await;
    answer_prompt(&server, view, 1, "public", "an open answer").await;
    let (_reader, before) = read_answer(&server, view, 2).await;
    assert!(shows(&before, "an open answer"), "{before:?}");
    let address = server.ready.address;
    socket::save_pattern(address, installed::id(7), &lock, 1, &private).await;
    server.ready.stop.send(()).unwrap();
    server.task.await.unwrap().unwrap();

    let server = serve_requests(dir.path(), &second, "model").await;
    run_verb(server.ready.address, &second, "hide", 9).await;
    answer_prompt(&server, view, 1, "private", "a hidden answer").await;
    // Only the writer can ask with the stored prompt. The other person
    // gets neither the private answer nor the earlier public answer.
    let (_reader, after) = read_answer(&server, view, 2).await;
    assert!(
        matches!(&after, ServerMessage::Refusal(r) if matches!(r.reason, Refusal::NotFound)),
        "{after:?}"
    );
    // Storing the very same words as the other writer gives that writer
    // a request of their own. It cannot revive the first writer's answer.
    run_verb_as(server.ready.address, &second, "hide", 10, 2).await;
    answer_prompt(&server, view, 2, "private", "another answer").await;
    let (_reader, own) = read_answer(&server, view, 2).await;
    assert!(shows(&own, "another answer"), "{own:?}");
    assert!(!shows(&own, "a hidden answer"), "{own:?}");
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
/// person who asks sees the answer in `view`.
async fn answer_prompt(server: &DemandServer, view: u32, signer: u8, prompt: &str, text: &str) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
    let (mut ws, message) = read_answer(server, view, signer).await;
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
    assert_eq!(body["messages"][0]["content"], prompt);
    stream.write_all(&connectors::answer(text)).await.unwrap();
    wait_for_answer(&mut ws, message, text).await;
}

/// Waits until a person sees `text`. `message` is the first one that they got.
async fn wait_for_answer(
    ws: &mut socket::Socket,
    mut message: commonfabric_core_server::protocol::ServerMessage,
    text: &str,
) {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
    while !shows(&message, text) {
        let next = tokio::time::timeout(LIMIT, socket::receive(ws)).await;
        message = next.unwrap_or_else(|_| panic!("the last message was {message:?}"));
    }
}

async fn subscribed_answer(
    root: &std::path::Path,
    source: &str,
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
    } = serve_demand(root, source, &compiled, "http").await;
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
        while !request.ends_with(br#""model":"small"}"#) {
            assert!(stream.read_buf(&mut request).await.unwrap() > 0);
        }
        stream
    }
    async fn answer(mut stream: TcpStream) {
        stream.write_all(&connectors::answer("done")).await.unwrap();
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
    } = serve_demand(dir.path(), &source, &compiled, "model").await;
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

/// CLIENT-53 and CLIENT-54: the page draws its members in the browser. A button
/// of the page calls a verb of one, which reads and writes a value per tab.
#[tokio::test]
async fn a_verb_of_a_member_uses_the_values_of_the_calling_tab() {
    let source = MEMBERS
        .replace("type PerUser,", "type PerUser, type PerSession,")
        .replace(
            "interface Pin { pinned: Default<boolean, false> }",
            r#"interface Pin { pinned: Default<boolean, false>; copied: Default<string, "">; mark: PerSession<Default<string, "none">> }
const local = handler<void, Pin>((_, s) => { s.mark = "local"; });"#,
        )
        .replace(
            "s.pinned = !s.pinned;",
            r#"s.pinned = !s.pinned; s.copied = s.mark; s.mark = "called";"#,
        )
        .replace(
            r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            r#"<div><strong>{s.pinned ? "Pinned" : "Free"}</strong><em>{s.mark}</em><code>{s.copied}</code>
              <button type="button" onClick={local(s)}>Local</button>
              <button type="button" onClick={toggle(s)}>Own</button></div>"#,
        );
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    app.open_parts().await;
    let alone = app.watch_provider("Note", 1).await;
    let show = |app: &Harness, tab: usize| {
        let view = app.view(tab);
        let get = |tag| view.all(tag).next().unwrap().text.clone();
        [get("strong"), get("em"), get("code")]
    };
    assert_eq!(show(&app, 0), ["Free", "none", ""]);

    // The page's button presses the verb of the note.
    let pressed = app.fire(0, click("Note")).await;
    assert!(
        matches!(pressed.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        pressed.outcome
    );
    assert_eq!(show(&app, 0), ["Pinned", "called", "none"]);
    assert_eq!(show(&app, 1), ["Pinned", "none", "none"]);
    assert_eq!(show(&app, alone), ["Pinned", "none", "none"]);

    // Only the browser knows this value until the next call carries it.
    app.fire(0, click("Local")).await;
    assert_eq!(show(&app, 0), ["Pinned", "local", "none"]);
    app.fire(0, click("Note")).await;
    assert_eq!(show(&app, 0), ["Free", "called", "local"]);
    app.fire(0, click("Note")).await;
    assert_eq!(show(&app, 0), ["Pinned", "called", "called"]);

    // The note's own button follows the same rule, here and on its own page.
    app.fire(1, click("Own")).await;
    assert_eq!(show(&app, 1), ["Free", "called", "none"]);
    assert_eq!(show(&app, 0), ["Free", "called", "none"]);
    app.fire(alone, click("Local")).await;
    app.fire(alone, click("Own")).await;
    assert_eq!(show(&app, alone), ["Pinned", "called", "local"]);
    app.shutdown().await;
}

/// CLIENT-53 and CLIENT-54: a page that stays open while the server is replaced
/// keeps working. Its session does not name `called-values`, so an event carries
/// no value of the called member, and the answer leaves out what the verb wrote.
#[tokio::test]
async fn an_earlier_browser_or_server_goes_without_the_values_of_a_called_member() {
    let source = MEMBERS
        .replace("type PerUser,", "type PerUser, type PerSession,")
        .replace(
            "interface Pin { pinned: Default<boolean, false> }",
            r#"interface Pin { pinned: Default<boolean, false>; mark: PerSession<Default<string, "none">> }
const local = handler<void, Pin>((_, s) => { s.mark = "local"; });"#,
        )
        .replace("s.pinned = !s.pinned;", r#"s.pinned = !s.pinned; s.mark = "called";"#)
        .replace(
            r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            r#"<div><strong>{s.pinned ? "Pinned" : "Free"}</strong><em>{s.mark}</em>
              <button type="button" onClick={local(s)}>Local</button>
              <button type="button" onClick={toggle(s)}>Own</button></div>"#,
        );
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    app.open_parts().await;
    let show = |app: &Harness| {
        let view = app.view(0);
        ["strong", "em"].map(|tag| view.all(tag).next().unwrap().text.clone())
    };
    app.reconnect_earlier(0).await;
    app.fire(0, click("Local")).await;
    assert_eq!(show(&app), ["Free", "local"]);

    // The call commits, and the tab keeps its value. So does the next one.
    for shown in ["Pinned", "Free"] {
        let press = app.submit(0, click("Note"));
        let sent = &press.event.as_ref().unwrap().session_values;
        assert!(matches!(sent[..], [] | [0, 0, 0, 0]), "{sent:?}");
        let outcome = app.settle(press).await.outcome;
        assert!(
            matches!(outcome, Some(Outcome::Committed { .. })),
            "{outcome:?}"
        );
        assert_eq!(show(&app), [shown, "local"]);
    }
    // The page's own values come back as before.
    app.fire(0, click("Own")).await;
    assert_eq!(show(&app), ["Pinned", "called"]);

    // On a session that names it, the tab gets what a call writes.
    app.fire(0, click("Local")).await;
    app.reconnect(0).await;
    app.fire(0, click("Note")).await;
    assert_eq!(show(&app), ["Free", "called"]);
    app.shutdown().await;
}

/// Members with a draft of `length` characters that their verb copies and clears.
fn drafts(length: usize) -> String {
    MEMBERS
        .replace("type PerUser,", "type PerUser, type PerSession,")
        .replace(
            "interface Pin { pinned: Default<boolean, false> }",
            r#"interface Pin { pinned: Default<boolean, false>; copied: Default<string, "">; draft: PerSession<Default<string, "">> }
const write = handler<void, Pin>((_, s) => { s.draft = "DRAFT"; });"#,
        )
        .replace("DRAFT", &"d".repeat(length))
        .replace("s.pinned = !s.pinned;", r#"s.copied = s.draft; s.draft = "";"#)
        .replace(
            r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            r#"<div><code>{s.copied}</code><em>{s.draft}</em>
              <button type="button" onClick={write(s)}>Write</button></div>"#,
        )
}

/// Returns how many copies and how many drafts of [`drafts`] a tab shows.
fn copies_and_drafts(app: &Harness) -> (usize, usize) {
    let view = app.view(0);
    let count = |tag| view.all(tag).filter(|e| !e.text.is_empty()).count();
    (count("code"), count("em"))
}

/// An event has a limited size. A press sends only what the called member can
/// read, however many drafts the page holds.
#[tokio::test]
async fn a_press_sends_the_draft_of_the_member_that_it_calls() {
    let mut app = Harness::crowd(compile(&drafts(1024)), &[1, 2], 99).await;
    app.open_parts().await;
    // The note comes after the 99 copies. The message has two bytes for each
    // character, so not all of these drafts would fit.
    for index in 60..100 {
        app.fire(0, click("Write").nth(index)).await;
    }
    assert_eq!(copies_and_drafts(&app), (0, 40));
    let pressed = app.fire(0, click("Note")).await;
    let sent = pressed.submission.event.unwrap().session_values.len();
    assert!((1024..4096).contains(&sent), "{sent}");
    assert!(
        matches!(pressed.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        pressed.outcome
    );
    assert_eq!(copies_and_drafts(&app), (1, 39));
    app.shutdown().await;
}

/// A handler can call the members of a stored list, which the browser does not
/// know before the handler runs. It then sends the drafts that fit. A verb that
/// reads another one is refused, and does not take the draft for empty.
#[tokio::test]
async fn a_verb_never_reads_a_draft_that_did_not_fit() {
    let source = drafts(8192)
        .replace(
            "interface Reader {",
            "interface Reader { kept: Default<{item: InstanceRef<Card>}[], []>;",
        )
        .replace(
            "export default pattern((s: PatternState<Reader>) => {",
            r#"const keep = handler<{item: InstanceRef<Card>}, Pick<Reader, "kept">>(({item}, s) => { s.kept.push({item}); });
const all = handler<void, Pick<Reader, "kept">>((_, s) => { for (const {item} of s.kept) item.toggle(); });
export default pattern((s: PatternState<Reader>) => {
  const kept = keep(s);"#,
        )
        .replace(
            "<div>{item}<button",
            r#"<div>{item}<button type="button" onClick={() => kept({item})}>Keep</button><button"#,
        )
        .replace("<nav>", r#"<button type="button" onClick={all(s)}>All</button><nav>"#);
    let mut app = Harness::crowd(compile(&source), &[1, 2], 9).await;
    app.open_parts().await;
    // The list is in the order of the titles, so the note comes after nine copies.
    app.fire(0, click("Keep").nth(9)).await;
    // The event also carries a draft that is still empty.
    let pressed = app.fire(0, click("All")).await.outcome;
    assert!(
        matches!(pressed, Some(Outcome::Committed { .. })),
        "{pressed:?}"
    );
    app.fire(0, click("Write").nth(9)).await;
    let pressed = app.fire(0, click("All")).await.outcome;
    assert!(
        matches!(pressed, Some(Outcome::Committed { .. })),
        "{pressed:?}"
    );
    assert_eq!(copies_and_drafts(&app), (1, 0));

    for index in 0..10 {
        app.fire(0, click("Write").nth(index)).await;
        if index < 9 {
            app.fire(0, click("Keep").nth(index)).await;
        }
    }
    let refused = app.fire(0, click("All")).await.outcome;
    assert!(
        matches!(&refused, Some(Outcome::Refused { reason } | Outcome::Rejected { reason })
            if reason.class() == ReasonClass::Unavailable),
        "{refused:?}"
    );
    assert_eq!(copies_and_drafts(&app), (1, 10));
    app.shutdown().await;
}

/// Presses each button of a page with members twice in one tab, and once in
/// another tab of the same person.
/// Returns the presses that did not read what the last one left in their tab.
async fn wrong_places(places: &[(&str, &str)]) -> Vec<String> {
    let step = r#"s.copied = s.mark; s.mark = "called";"#;
    let source = MEMBERS
        .replace("type PerUser,", "type PerUser, type PerSession,")
        .replace(
            "interface Pin { pinned: Default<boolean, false> }",
            r#"interface Tab { copied: Default<string, "">; mark: PerSession<Default<string, "none">> }
interface Pin extends Tab { pinned: Default<boolean, false> }"#,
        )
        .replace("s.pinned = !s.pinned;", step)
        .replace(
            r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            "<h3>{s.copied}</h3>",
        )
        .replace("interface Reader {", "interface Reader extends Tab {")
        .replace(
            "export default pattern((s: PatternState<Reader>) => {",
            r#"interface None { none?: boolean }
interface Verbs { page: Verb<None>; member: Verb<{ item: InstanceRef<Card> }>; item: InstanceRef<Card> }
const step = handler<None, Tab>((_, s) => { STEP });
const Inner = pattern((s: PatternState<Verbs>) => ({
  [UI]: <div><button type="button" onClick={() => s.page({})}>Inner page</button>
    <button type="button" onClick={() => s.member({ item: s.item })}>Inner member</button></div>,
}));
const Part = pattern((s: PatternState<Verbs>) => ({
  [UI]: <div><button type="button" onClick={() => s.page({})}>Part page</button>
    <button type="button" onClick={() => s.member({ item: s.item })}>Part member</button>
    <Inner page={s.page} member={s.member} item={s.item} /></div>,
}));
export default pattern((s: PatternState<Reader>) => {"#,
        )
        .replace("STEP", step)
        .replace(
            "<div>{item}<button",
            "<div>{item}<Part page={step(s)} member={send(s)} item={item} /><button",
        )
        .replace(
            r#"<button type="button" onClick={flip(s)}>"#,
            r#"<h1>{s.copied}</h1><button type="button" onClick={() => step(s)({})}>Page</button>
    <button type="button" onClick={flip(s)}>"#,
        );
    let plan = compile(&source);
    let mut wrong = vec![];
    for &(button, shown) in places {
        let mut app = Harness::members(plan.clone(), &[1, 2, 1], None).await;
        app.open_parts().await;
        for (tab, copied) in [(0, "none"), (0, "called"), (2, "none")] {
            let pressed = app.fire(tab, click(button).nth(0)).await.outcome;
            let text = app.view(tab).all(shown).next().map(|n| n.text.clone());
            if !matches!(pressed, Some(Outcome::Committed { .. }))
                || text.as_deref() != Some(copied)
            {
                wrong.push(format!(
                    "{button}, tab {tab}: {text:?}, not {copied:?}: {pressed:?}"
                ));
            }
        }
        app.shutdown().await;
    }
    wrong
}

/// CLIENT-53 and CLIENT-54: the called handler decides which values per tab an
/// event reads and writes. The place of the button does not matter.
#[tokio::test]
async fn a_button_at_any_place_uses_the_values_of_the_member_that_it_calls() {
    let places = ["Note", "Part member", "Inner member"].map(|button| (button, "h3"));
    let wrong = wrong_places(&places).await;
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
#[ignore = "a page that the server draws does not keep the values per tab of its own handlers yet"]
async fn a_button_at_any_place_uses_the_values_of_the_page() {
    let places = ["Page", "Part page", "Inner page"].map(|button| (button, "h1"));
    let wrong = wrong_places(&places).await;
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// CLIENT-54: a page calls a verb of its own instance. The tab gets what both
/// runs left, and of a field that both wrote, the later value.
#[tokio::test]
async fn a_verb_that_calls_its_own_instance_adds_to_the_values_of_the_tab() {
    let source = MEMBERS
        .replace("type PerUser,", "type PerUser, type PerSession,")
        .replace(
            "interface Reader {",
            r#"interface Tab {
  copied: Default<string, "">;
  first: PerSession<Default<string, "none">>;
  mark: PerSession<Default<string, "none">>;
}
const again = handler<void, Tab>((_, s) => { s.copied = s.mark; s.mark = "called"; });
const keep = handler<void, Tab>((_, s) => { s.copied = s.mark; });
interface Reader extends Tab {"#,
        )
        .replace(
            "handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });",
            r#"handler<{item: InstanceRef<Card>}, Tab>(({item}, s) => {
  s.first = "caller"; s.mark = "caller"; item.toggle();
});"#,
        )
        .replace(
            "return { [UI]: <div>\n    {s.picking",
            r#"return { title: "Self", toggle: again(s), [UI]: <div>
    <h1>{s.copied}</h1><h2>{s.first}</h2><h3>{s.mark}</h3>
    <button type="button" onClick={keep(s)}>Keep</button>
    {s.picking"#,
        )
        .replace("<div>{item}<button", "<div><button");
    // The page is a member of its own list.
    let mut plan = compile(&source);
    let mut page = decode_executable(&plan.plan_bytes).unwrap();
    let interface = &mut page.interface;
    let (&id, contract) = interface.requires.first_key_value().unwrap();
    interface.provides.insert(id, contract.clone());
    plan.plan_bytes = encode_executable(&page).unwrap();
    plan.plan_hash = executable_hash(&page).unwrap().0;
    let mut app = Harness::members(plan, &[1, 2, 1], None).await;
    let show = |app: &Harness, tab: usize| {
        ["h1", "h2", "h3"].map(|tag| app.view(tab).one(tag).text.clone())
    };
    let pressed = app.fire(0, click("Self")).await.outcome;
    assert!(
        matches!(pressed, Some(Outcome::Committed { .. })),
        "{pressed:?}"
    );
    assert_eq!(show(&app, 0), ["caller", "caller", "called"]);
    assert_eq!(show(&app, 2), ["caller", "none", "none"]);
    app.fire(0, click("Keep")).await;
    assert_eq!(show(&app, 2), ["called", "none", "none"]);

    // The called verb can bring data that the space stores into the page. A browser
    // of an earlier build could not say so when it later sends that data on.
    app.reconnect_earlier(0).await;
    let shown = show(&app, 0);
    let pressed = app.fire(0, click("Self")).await.outcome;
    assert!(
        matches!(&pressed, Some(Outcome::Refused { reason }) if reason.class() == ReasonClass::Unavailable),
        "{pressed:?}"
    );
    assert_eq!(show(&app, 0), shown);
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

/// Serves the pattern to two members. Its handlers can make instances of the
/// patterns that it links, which needs their saved source.
async fn with_saved_source(source: &str) -> Harness {
    let compiled = compile(source);
    let lock = compiled.updated_lock.clone();
    let app = Harness::install(compiled, &[1, 2]).await;
    socket::save_pattern(app.addr, installed::id(7), &lock, 1, source).await;
    // The server starts again so that the views open after the save.
    app.restart(compile(source), &[1, 2]).await
}

/// Serves the pattern to two members. The page lists the first.
async fn letters(source: &str) -> Harness {
    let mut app = with_saved_source(source).await;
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

// A letter whose text nobody may read yet can be written. The page lists it.
#[tokio::test]
async fn a_new_instance_can_have_a_role_without_people() {
    let source = LETTERS.replace("readers: [person]", "readers: []");
    assert_ne!(source, LETTERS);
    let mut app = letters(&source).await;
    let written = app.fire(1, click("Write")).await;
    assert!(
        matches!(written.outcome, Some(Outcome::Committed { .. })),
        "{:?}",
        written.outcome
    );
    app.reload(1).await;
    assert_eq!(app.view(1).one("i").text, "1");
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

/// Four calls: one of the space, one of the person, one that its handler
/// refuses, and one for each row.
const CALLS: &str = r#"
import { handler, once, pattern, UI, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
interface State {
  open: Default<boolean, false>;
  visits: Default<number, 0>;
  greeting: PerUser<Default<string, "not greeted">>;
  greeted: Default<number, 0>;
  rooms: Default<{ name: string }[], []>;
}
const visit = handler<{ by: number }, State>(({ by }, s) => {
  s.visits += by;
  return s.visits;
});
const greet = handler<{ text: string }, State>(({ text }, s) => {
  s.greeting = text;
  s.greeted += 1;
  return s.greeted;
});
const refuse = handler<{ by: number }, State>(({ by }, s) => {
  if (by > 0) throw new Error("Closed");
  s.visits = by;
});
const prepare = handler<{ name: string }, State>(({ name }, s) => { s.visits += name.length; });
const add = handler<void, State>((_, s) => {
  s.open = true;
  s.rooms.push({ name: "hall" });
});
export const Calls = pattern((s: PatternState<State>) => {
  const visiting = visit(s);
  const greeting = greet(s);
  const refusing = refuse(s);
  const preparing = prepare(s);
  const whole = once<number>(visiting, s.open ? { by: 1 } : undefined);
  const own = once<PerUser<number>>(greeting, { text: "hello" });
  const refused = once(refusing, s.open ? { by: 1 } : undefined);
  return { visiting, greeting, refusing, preparing, add: add(s), [UI]: <div>
    <p>{whole.pending ? "waits" : whole.result === undefined ? "none" : `result ${whole.result}`}</p>
    <p>{own.pending ? "waits" : own.result === undefined ? "none" : `${s.greeting} ${own.result}`}</p>
    <p>{refused.pending ? "waits" : refused.error === undefined ? "sent" : "refused"}</p>
    {s.rooms.map((room) => <p>{once(preparing, { name: room.name }).pending ? "waits" : room.name}</p>)}
    <button type="button" onClick={add(s)}>Add</button>
  </div> };
});
"#;

/// LANG-136: a page that is open while a call finishes shows its state, and so
/// does a page that opens later.
#[tokio::test]
async fn a_page_shows_that_a_call_is_finished() {
    let plan = || compile(CALLS);
    let mut app = Harness::install(plan(), &[1, 2]).await;
    let shown = |view: &View| texts(view, "p");
    // Each person has their own greeting, which counts the ones so far.
    let mut greetings = Vec::new();
    for viewer in 0..2 {
        app.wait(viewer, |view| shown(view)[1] != "waits").await;
        greetings.push(shown(app.view(viewer)).swap_remove(1));
        assert_eq!(
            shown(app.view(viewer)),
            ["waits", &greetings[viewer], "waits"]
        );
    }
    assert!(greetings.iter().all(|text| text.starts_with("hello ")));
    assert_ne!(greetings[0], greetings[1]);
    app.fire(0, click("Add")).await;
    let after = |viewer: usize| ["result 1", &greetings[viewer], "refused", "hall"];
    for viewer in 0..2 {
        app.wait(viewer, |view| shown(view) == after(viewer)).await;
        app.reload(viewer).await;
        assert_eq!(shown(app.view(viewer)), after(viewer));
    }
    let app = app.restart(plan(), &[1, 2]).await;
    for viewer in 0..2 {
        assert_eq!(shown(app.view(viewer)), after(viewer));
    }
    app.shutdown().await;
}

/// The same for the call of an instance that another page lists.
#[tokio::test]
async fn a_page_shows_that_a_call_of_a_listed_instance_is_finished() {
    const NOTE: &str = r#"
interface Marks { opened: Default<boolean, false>; marks: Default<number, 0> }
const open = handler<void, Marks>((_, s) => { s.opened = true; });
const mark = handler<{ by: number }, Marks>(({ by }, s) => { s.marks += by; });
export const Note = pattern((s: PatternState<Marks>) => {
  const marking = mark(s);
  const marked = once(marking, s.opened ? { by: 1 } : undefined);
  return { title: "Note", toggle: open(s), marking, [UI]: <main>
    <b>{marked.pending ? "waits" : `marked ${s.marks}`}</b>
    <button type="button" onClick={open(s)}>Open</button>
  </main> };
});
export const Poll"#;
    // The handler says which contract the pattern fits. Nothing calls it.
    const MAKER: &str = r#"interface Made { notes: Default<{ note: InstanceRef<Card> }[], []> }
const make = handler<void, Made>((_, s) => {
  const note: InstanceRef<Card> = Note({});
  s.notes.push({ note });
});
export const Maker = pattern((s: PatternState<Made>) => ({ make: make(s) }));
interface Reader {"#;
    let (before, rest) = MEMBERS.split_once("export const Note").unwrap();
    let (_, after) = rest.split_once("export const Poll").unwrap();
    let before = before.replace("import { handler,", "import { handler, once,");
    let after = after
        .replace("  const note = Note({});\n", "")
        .replace("<Adapter item={note}/>", "")
        .replace("interface Reader {", MAKER);
    let plan = compile(&format!("{before}{NOTE}{after}"));
    let mut app = Harness::members(plan.clone(), &[1, 2], None).await;
    async fn open_note(app: &mut Harness, note: [u8; 32], signer: u8) -> usize {
        let parts = socket::part_rows(&app.first(signer).await);
        let listed = parts.into_iter().find(|&id| id == note).unwrap();
        app.open_part(listed, signer).await.unwrap()
    }

    let note = app.provider("Note");
    let marked = |view: &View| view.one("b").text.clone();
    let pages = [
        open_note(&mut app, note, 1).await,
        open_note(&mut app, note, 2).await,
    ];
    for page in pages {
        assert_eq!(marked(app.view(page)), "waits");
    }
    app.fire(pages[1], click("Open")).await;
    for (viewer, page) in pages.into_iter().enumerate() {
        app.wait(page, |view| marked(view) == "marked 1").await;
        app.reload(viewer).await;
        let reopened = open_note(&mut app, note, viewer as u8 + 1).await;
        assert_eq!(marked(app.view(reopened)), "marked 1");
    }
    let mut app = app.restart(plan, &[1, 2]).await;
    for signer in [1, 2] {
        let page = open_note(&mut app, note, signer).await;
        assert_eq!(marked(app.view(page)), "marked 1");
    }
    app.shutdown().await;
}

/// A page with `body`, whose button counts and makes the call due. `KEY` is
/// empty, or the third argument of the call.
fn page_with_call(state: &str, body: &str, key: &str) -> String {
    r#"
import { handler, once, pattern, UI, type Confidential, type CurrentPrincipal, type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
interface State { count: Default<number, 0>; marks: Default<number, 0>; STATE }
const mark = handler<{ by: number }, State>(({ by }, s) => { s.marks += by; });
const add = handler<void, State>((_, s) => { s.count += 1; });
export const Page = pattern((s: PatternState<State>) => {
  const marking = mark(s);
  const marked = once(marking, s.count > 0 ? { by: 1 } : undefined KEY);
  return { marking, add: add(s), [UI]: <div>
    <h1>{s.count}</h1><p>{marked.pending ? "waits" : `marked ${s.marks}`}</p>BODY
    <button type="button" onClick={add(s)}>Add</button>
  </div> };
});
"#
    .replace("STATE", state)
    .replace("BODY", body)
    .replace("KEY", key)
}

/// A press on a page that shows a call has its result before the server answers.
#[tokio::test]
async fn a_press_beside_a_call_has_its_result_at_once() {
    for (state, body) in [
        ("", ""),
        (
            "rooms: Default<{ name: string }[], []>;",
            "{s.rooms.map((r) => <i>{r.name}</i>)}",
        ),
        (r#"mine: PerUser<Default<string, "x">>;"#, "<i>{s.mine}</i>"),
    ] {
        let source = page_with_call(state, body, "");
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        for count in ["1", "2"] {
            let pressed = app.submit(0, click("Add"));
            assert_eq!(pressed.predicted.one("h1").text, count, "{state}");
            app.settle(pressed).await;
            for viewer in 0..2 {
                app.wait(viewer, |view| {
                    view.one("h1").text == count && view.one("p").text == "marked 1"
                })
                .await;
            }
        }
        app.shutdown().await;
    }
}

/// The label of a call says who wrote the text that it sends.
#[tokio::test]
async fn a_page_shows_the_result_of_a_call_with_an_authors_text() {
    let source = page_with_call(
        "rooms: Default<{ name: string }[], []>;",
        r#"{s.rooms.map((r) => <i>{once<string>(naming, { name: r.name }).result ?? "none"}</i>)}
    <cf-input value="" oncf-submit={open(s)} />"#,
        "",
    )
    .replace(
        "const add =",
        r#"const name = handler<{ name: string }, State>(({ name }) => `room ${name}`);
const open = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.rooms.push({ name: detail.value });
});
const add ="#,
    )
    .replace(
        "  return { marking,",
        "  const naming = name(s);\n  return { naming, marking,",
    );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    let mut shown = Vec::new();
    for (actor, title) in [(0, "hall"), (1, "attic")] {
        app.fire(actor, publish(title)).await;
        shown.push(format!("room {title}"));
        for viewer in 0..2 {
            app.wait(viewer, |view| texts(view, "i") == shown).await;
            app.reload(viewer).await;
            assert_eq!(texts(app.view(viewer), "i"), shown);
        }
    }
    app.shutdown().await;
}

/// A call with a key has a state for each key. The page shows the one for the
/// key of now, which the server chooses.
#[tokio::test]
async fn a_page_shows_the_state_for_the_current_key() {
    let source = page_with_call(
        "",
        r#"<i>{asked.result ?? "none"}</i>
    <button type="button" onClick={back(s)}>Back</button>"#,
        "",
    )
    .replace(
        "const add =",
        r#"const ask = handler<{ by: number }, State>(({ by }) => `answer ${by}`);
const back = handler<void, State>((_, s) => { s.count -= 1; });
const add ="#,
    )
    .replace(
        "  return { marking,",
        r#"  const asking = ask(s);
  const asked = once<string>(asking, { by: s.count }, s.count);
  return { asking, back: back(s), marking,"#,
    );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    for (press, answer) in [
        ("Add", "answer 1"),
        ("Add", "answer 2"),
        ("Back", "answer 1"),
        ("Back", "answer 0"),
    ] {
        app.fire(0, click(press)).await;
        for viewer in 0..2 {
            app.wait(viewer, |view| view.one("i").text == answer).await;
        }
    }
    app.reload(1).await;
    assert_eq!(app.view(1).one("i").text, "answer 0");
    app.shutdown().await;
}

/// An agent request waits in the outbox for a harness. Store each answer
/// while the server is stopped and check what both pages show on return.
#[tokio::test]
async fn a_page_shows_the_answer_of_an_agent() {
    let source = page_with_call(
        "",
        r#"<i>{asked.pending ? "asks" : asked.error !== undefined ? "failed" : asked.result ?? ""}</i>"#,
        "",
    )
    .replace("import { handler,", "import { agent, handler,")
    .replace(
        "  return { marking,",
        r#"  const asked = agent<string>(s.count > 0 ? { prompt: "Look" } : undefined);
  return { marking,"#,
    );
    use commonfabric_core_ir::plan::{RulePrincipal, Text};
    use commonfabric_core_store::{
        outbox::{Failure, OutboxResponse},
        schema::Value as Stored,
    };
    let compiled = compile(&source);
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let (rule, output) = plan
        .rules
        .iter()
        .find_map(|(&id, rule)| match rule.principal {
            RulePrincipal::Writer {
                agent: true,
                output,
                ..
            } => Some((id, output)),
            _ => None,
        })
        .unwrap();
    let found = Text::from(r#""found""#);
    for (response, expected) in [
        (OutboxResponse::Error(Failure::Expired), "failed"),
        (OutboxResponse::Ok(found.index_key().to_vec()), "found"),
    ] {
        let mut app = Harness::install(compiled.clone(), &[1, 2]).await;
        app.fire(0, click("Add")).await;
        for viewer in 0..2 {
            app.wait_for_call(viewer, rule).await;
            assert_eq!(app.view(viewer).one("i").text, "asks");
        }
        let app = app
            .change_states(compiled.clone(), &[1, 2], |row, _| {
                if row.fields.get(&8) == Some(&Stored::Int(0)) {
                    commonfabric_core_exec::firing::answer(
                        &plan,
                        output,
                        &json!({"type":"string"}),
                        &response,
                        row,
                    )
                    .unwrap();
                }
            })
            .await;
        for viewer in 0..2 {
            assert_eq!(app.view(viewer).one("i").text, expected);
        }
        app.shutdown().await;
    }
}

/// A page that was away while the calls finished gets their states with the
/// rows that it missed.
#[tokio::test]
async fn a_page_that_returns_shows_that_a_call_is_finished() {
    let mut app = Harness::install(compile(&page_with_call("", "", "")), &[1, 2]).await;
    let done = |view: &View| view.one("p").text == "marked 1";
    let away = app.leave().await;
    app.fire(0, click("Add")).await;
    app.wait(0, done).await;
    assert!(app.returns(away).await);
    assert!(done(app.view(1)), "{:?}", app.view(1));
    app.shutdown().await;
}

/// A removed row takes its call along, and a new row has a call of its own.
#[tokio::test]
async fn a_page_shows_the_calls_of_the_rows_that_remain() {
    // Finishing the call changes only its state, whose owner is the room.
    // A write to the instance would refresh the page on its own.
    let source = CALLS
        .replace("s.visits += name.length;", "return name;")
        .replace(
            "export const Calls",
            r#"const clear = handler<void, State>((_, s) => {
  const first = s.rooms.at(0);
  if (first !== undefined) s.rooms.remove(first);
});
export const Calls"#,
        )
        .replace(
            "onClick={add(s)}>Add</button>",
            r#"onClick={add(s)}>Add</button><button type="button" onClick={clear(s)}>Clear</button>"#,
        );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    let rooms = |view: &View| texts(view, "p").split_off(3);
    for (press, shown) in [
        ("Add", &["hall"][..]),
        ("Add", &["hall"; 2]),
        ("Clear", &["hall"]),
        ("Clear", &[]),
        ("Add", &["hall"]),
    ] {
        app.fire(0, click(press)).await;
        for viewer in 0..2 {
            app.wait(viewer, |view| rooms(view) == shown).await;
        }
    }
    app.shutdown().await;
}

/// One call returns what only the creator may read, and another one is sent
/// because of it. Everybody else keeps the page, without what shows either of
/// them. The second press takes the event of the second call back for a public
/// reason, and everybody then reads this call as pending.
#[tokio::test]
async fn a_result_that_a_person_may_not_read_leaves_the_rest_of_the_page() {
    let source = page_with_call(
        r#"note: PerUser<Confidential<Default<string, "plan">, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]>>;"#,
        r#"<i>{told.result ?? "none"}</i><b>{kept.pending ? "waits" : "kept"}</b>"#,
        "",
    )
    .replace(
        "const add =",
        "const tell = handler<{ by: number }, State>((_, s) => s.note);\nconst add =",
    )
    .replace(
        "  return { marking,",
        r#"  const telling = tell(s);
  const told = once<string>(telling, s.count > 0 ? { by: 1 } : undefined);
  const kept = once<string>(telling, s.count > 1 ? undefined : told.result === "plan" ? { by: 2 } : undefined);
  return { telling, marking,"#,
    );
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, click("Add")).await;
    app.wait(0, |view| {
        view.one("i").text == "plan" && view.one("b").text == "kept"
    })
    .await;
    for reload in [false, true] {
        if reload {
            app.reload(1).await;
        }
        app.wait(1, |view| view.one("p").text == "marked 1").await;
        assert_eq!(app.view(1).one("h1").text, "1");
        assert_eq!(app.view(1).one("i").text, "");
        assert_eq!(app.view(1).one("b").text, "");
    }
    app.fire(0, click("Add")).await;
    for (viewer, told) in [(0, "plan"), (1, "")] {
        app.wait(viewer, |view| view.one("h1").text == "2").await;
        assert_eq!(app.view(viewer).one("i").text, told);
        assert_eq!(app.view(viewer).one("b").text, "waits");
        assert_eq!(app.received(viewer, "plan"), viewer == 0);
    }
    app.shutdown().await;
}

/// Two calls with results, and a list that a third result filters and counts.
fn page_with_results() -> CompiledPlan {
    let body = r#"<i>{told.result ?? "none"}</i><b>{kept.pending ? "waits" : "kept"}</b>
    <ul>{listed.map((room) => <li><strong>{room.name}</strong></li>)}</ul><em>{listed.length}</em>
    <ol>{asked.filter((room) => room.answer === undefined).map((room) => <li><small>{room.name}</small></li>)}</ol>
    {s.rooms.filter((room) => room.name !== told.result).map((room) => <h4>{room.name}</h4>)}"#;
    let source = page_with_call("rooms: Default<{ name: string }[], []>;", body, "")
        .replace(
            "const add =",
            "const tell = handler<{ by: number }, State>(({ by }) => `note ${by}`);\nconst add =",
        )
        .replace(
            "s.count += 1; });",
            r#"s.count += 1; s.rooms.push({ name: "hall" }); });"#,
        )
        .replace(
            "  return { marking,",
            r#"  const telling = tell(s);
  const told = once<string>(telling, s.count > 0 ? { by: 1 } : undefined);
  const kept = once<string>(telling, s.count > 0 ? { by: 2 } : undefined);
  const listed = s.rooms.filter(() => once<string>(telling, { by: 3 }).result === undefined);
  const asked = s.rooms.map((room) => {
    const answer = once<string>(telling, { by: 3 });
    return { name: room.name, answer: answer.result };
  });
  return { telling, marking,"#,
        );
    compile(&source)
}

/// Gives the results that `page_with_results` shows a label for the first person
/// alone, and the fact that the second note was sent as well.
fn keep_for_the_first(row: &mut commonfabric_core_store::binding::Row, private: u32) {
    use commonfabric_core_store::schema::Value;
    let Some(Value::Record(state)) = row.fields.get(&11) else {
        return;
    };
    let note = |by| state.get(&2) == Some(&Value::text(&format!("note {by}").as_str().into()));
    if note(2) {
        row.labels.existence = private;
    }
    if (1..4).any(note) {
        row.field_labels.insert(11, private);
    }
}

/// A list that needs such a result to choose its rows takes the call as pending,
/// and the number that the page computes from it is left out. A session that reads
/// for the first person with a limit of its own gets the same page as somebody
/// else.
#[tokio::test]
async fn a_limited_session_keeps_the_page_and_its_lists() {
    let home = commonfabric_core_ir::plan::decode_executable(&compile(HOME).plan_bytes).unwrap();
    let dir = Harness::seed(&page_with_results(), &[1, 2]);
    installed::root(dir.path(), 1, &socket::key(1), &home);
    let mut app = Harness::start(dir, page_with_results(), &[1, 2]).await;
    let shown = |view: &View| {
        let one = |tag| view.one(tag).text.clone();
        let rows = |tag| texts(view, tag).len();
        (
            ["p", "h1", "i", "b", "em"].map(one),
            ["strong", "small", "h4"].map(rows),
        )
    };
    let page = |parts: [&str; 5], rows: [usize; 3]| (parts.map(String::from), rows);
    let all = |count: usize| {
        page(
            ["marked 1", &count.to_string(), "note 1", "kept", "0"],
            [0, 0, count],
        )
    };
    // The row that the second press adds has calls of its own, which are public.
    let some = |count: usize| {
        page(
            ["marked 1", &count.to_string(), "", "waits", ""],
            [1, 1, count],
        )
    };
    app.fire(0, click("Add")).await;
    for viewer in 0..2 {
        app.wait(viewer, |view| shown(view) == all(1)).await;
    }
    let mut app = app
        .change_states(page_with_results(), &[1, 2], keep_for_the_first)
        .await;
    let limited = app.read_for_the_first(3).await;
    for (viewer, page) in [(0, all(1)), (1, some(1)), (limited, some(1))] {
        assert_eq!(shown(app.view(viewer)), page, "{viewer}");
    }
    app.fire(0, click("Add")).await;
    for (viewer, page) in [(0, all(2)), (1, some(2)), (limited, some(2))] {
        app.wait(viewer, |view| shown(view) == page).await;
        assert_eq!(app.received(viewer, "note 1"), viewer == 0);
    }
    app.shutdown().await;
}

/// The server answers a page that returns with what it missed or with a whole
/// page. Which of the two it is must not tell a person that there is a call that
/// they may not know of.
#[tokio::test]
async fn a_returning_page_does_not_say_that_a_call_was_sent() {
    let plan = || compile(&page_with_call("", "", ""));
    for (hidden, continues, shown) in [(true, true, "waits"), (false, false, "")] {
        let mut app = Harness::install(plan(), &[1, 2]).await;
        app.fire(0, click("Add")).await;
        app.wait(0, |view| view.one("p").text == "marked 1").await;
        let mut app = app
            .change_states(plan(), &[1, 2], |row, private| {
                if hidden {
                    row.labels.existence = private;
                }
                row.field_labels.insert(11, private);
            })
            .await;
        assert_eq!(app.view(1).one("p").text, shown);
        let away = app.leave().await;
        app.fire(0, click("Add")).await;
        assert_eq!(app.returns(away).await, continues, "{hidden}");
        assert_eq!(app.view(1).one("h1").text, "2");
        assert_eq!(app.view(1).one("p").text, shown);
        app.shutdown().await;
    }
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

/// A page stays when its handler makes an instance of another pattern that has
/// fields of its own. The button works again for the next one. Another program of
/// the server delivers a page that shows the answer of a model.
#[tokio::test]
async fn a_page_stays_when_its_handler_makes_an_instance() {
    const NOTES: &str = r#"
import { handler, pattern, UI, type Default, type InstanceRef, type PatternState } from "@commonfabric/pattern-language";
interface Shown { title: string }
interface Marks { marks: Default<number, 0> }
export const Note = pattern((s: PatternState<Marks>) => ({ title: "Note", [UI]: <p>{s.marks}</p> }));
interface State { count: Default<number, 0>; notes: Default<{ note: InstanceRef<Shown> }[], []> }
const make = handler<void, State>((_, s) => {
  const note: InstanceRef<Shown> = Note({});
  s.notes.push({ note });
  s.count += 1;
});
export default pattern((s: PatternState<State>) => ({ make: make(s), [UI]: <div>
  <h1>{s.count}</h1><button type="button" onClick={make(s)}>Make</button>
  {s.notes.map(({ note }) => <section>{note}</section>)}
</div> }));
"#;
    let asking = NOTES
        .replace("import { handler,", "import { generateText, handler,")
        .replace(
            "</h1>",
            r#"</h1><b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#,
        );
    for source in [NOTES, &asking] {
        let compiled = compile(source);
        let lock = compiled.updated_lock.clone();
        let app = Harness::install(compiled, &[1, 2]).await;
        // The handler makes the instance from the saved source. The server starts
        // again, so that the pages open after it was saved.
        socket::save_pattern(app.addr, installed::id(7), &lock, 1, source).await;
        let mut app = app.restart(compile(source), &[1, 2]).await;
        for count in 1..3 {
            app.fire(0, click("Make")).await;
            for viewer in 0..2 {
                app.wait(viewer, |view| {
                    view.one("h1").text == count.to_string() && view.all("section").count() == count
                })
                .await;
            }
        }
        app.reload(1).await;
        assert_eq!(app.view(1).all("section").count(), 2);
        app.shutdown().await;
    }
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
    for (i, mut app) in apps.into_iter().enumerate() {
        let tab = if i == 2 {
            app.watch_provider("Note", 1).await
        } else {
            0
        };
        let mut saved = "";
        for text in ["Bread", "Rolls"] {
            let started = app.fire(tab, click("Start")).await;
            assert!(matches!(started.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(tab).one("cf-input").value, saved);
            app.fire(tab, edit(text)).await;
            assert!(!app.view(tab).refused, "{text}");
            let stored = app.fire(tab, click("Save")).await;
            assert!(matches!(stored.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(tab).one("cf-input").value, "", "{text}");
            saved = text;
        }
        app.fire(tab, click("Start")).await;
        assert_eq!(app.view(tab).one("cf-input").value, saved);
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

/// A field of the tab names a row that another tab removed, one that only
/// another person may read, or one that never existed. A press with such a field
/// goes on, and all three give the same answer (DATA-15).
#[tokio::test]
async fn a_press_goes_on_with_a_field_of_the_tab_that_names_no_row() {
    let source = r#"
import { type Default, handler, isUnavailable, pattern, type PatternState, type PerSession, type PerUser, UI } from "@commonfabric/pattern-language";
interface Row { name: string }
interface State {
  rows: PerUser<Default<Row[], []>>;
  report: Default<string, "">;
  chosen?: PerSession<FIELD>;
}
const add = handler<void, State>((_, s) => { s.rows.push({ name: "row" }); });
const choose = handler<{ row: Row }, State>(({ row }, s) => {
  s.chosen = VALUE;
  s.report = s.chosen === undefined ? "none" : "chosen";
});
const report = handler<void, State>((_, s) => {
  s.report = READ;
});
const remove = handler<void, State>((_, s) => {
  const row = s.rows.at(0);
  if (row !== undefined) s.rows.remove(row);
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={remove(s)}>Remove</button>
  <button onClick={report(s)}>Report</button><p>{s.report}</p>
  {s.rows.map((row) => <div><button onClick={() => choose(s)({ row })}>Choose</button></div>)}
</main> }));"#;
    /// Presses "Report" and returns what the page states of the tab.
    async fn stated(app: &mut Harness, viewer: usize) -> Vec<u8> {
        let press = app.submit(viewer, click("Report"));
        let values = press.event.as_ref().unwrap().session_values.clone();
        app.settle(press).await;
        values
    }
    let mut seen = vec![];
    for (kind, field, value, read) in [
        ("optional", "Row", "row", "s.chosen?.name ?? \"none\""),
        (
            "required",
            "{ row: Row }",
            "{ row }",
            "s.chosen === undefined ? \"none\" : isUnavailable(s.chosen.row.name) ? \"gone\" : s.chosen.row.name",
        ),
    ] {
        let source = source
            .replace("FIELD", field)
            .replace("VALUE", value)
            .replace("READ", read);
        let mut app = Harness::install(compile(&source), &[1, 1, 2]).await;
        for viewer in [1, 1, 1, 1, 2] {
            app.fire(viewer, click("Add")).await;
        }
        let mut values = vec![];
        for row in 0..4 {
            app.fire(0, click("Choose").nth(row)).await;
            values.push(stated(&mut app, 0).await);
        }
        app.fire(2, click("Choose")).await;
        let theirs = stated(&mut app, 2).await;
        let removed = values[0].clone();
        assert_eq!(removed.len(), theirs.len());
        // The four values differ only in the identifiers of their rows.
        let with = |id: &dyn Fn(usize) -> u8| -> Vec<u8> {
            let same = |at: usize| values.iter().all(|value| value[at] == removed[at]);
            (0..removed.len())
                .map(|at| if same(at) { removed[at] } else { id(at) })
                .collect()
        };
        let hidden = with(&|at| theirs[at]);
        let never = with(&|at| removed[at] ^ 0x55);
        app.fire(1, click("Remove")).await;
        for (case, stated) in [
            ("removed", &removed),
            ("hidden", &hidden),
            ("never", &never),
        ] {
            for name in ["Report", "Choose"] {
                let mut press = app.submit(0, click(name).nth(0));
                press.event.as_mut().unwrap().session_values = stated.clone();
                let outcome = match app.settle(press).await.outcome {
                    Some(Outcome::Committed { .. }) => "committed".to_string(),
                    other => format!("{other:?}"),
                };
                let shown = app.view(1).one("p").text.clone();
                seen.push((kind, case, name, outcome, shown));
            }
        }
        app.shutdown().await;
    }
    for (kind, _, name, outcome, shown) in &seen {
        let expected = match (*kind, *name) {
            (_, "Choose") => "chosen",
            ("optional", _) => "none",
            _ => "gone",
        };
        assert_eq!(
            (outcome.as_str(), shown.as_str()),
            ("committed", expected),
            "{seen:#?}"
        );
    }
}

/// A page with one private text of `SCOPE`, which its control shows as `VALUE`.
const PRIVATE_DRAFT: &str = r#"
import { type Confidential, type CurrentPrincipal, type Default, generateText, handler, pattern, type PatternState, type SCOPE, UI } from "@commonfabric/pattern-language";
type Mine = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
interface State {
  draft: SCOPE<Confidential<string, Mine> | undefined>;
  title: Default<string, "Notes">;
  turns: Default<number, 0>;
}
const edit = handler<{ detail: { value: string } }, Pick<State, "draft">>(
  ({ detail }, s) => { s.draft = detail.value; }
);
const clear = handler<void, Pick<State, "draft">>((_, s) => { s.draft = undefined; });
const next = handler<void, Pick<State, "turns">>((_, s) => { s.turns = s.turns + 1; });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <cf-input value={VALUE} oncf-input={edit(s)} />
  <button onClick={clear(s)}>Clear</button><button onClick={next(s)}>Next</button>
  <p>{s.title}</p>ANSWER
</main> }));"#;

/// A text control shows its own private field only while that field holds a
/// text. Before the first letter, and after a handler removed the text, the
/// control is empty and the rest of the page stays. The directory serves the
/// page that asks a model, the engine serves the other one.
#[tokio::test]
async fn a_control_whose_private_text_is_absent_is_empty() {
    let answer = r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#;
    for scope in ["PerSession", "PerUser"] {
        for value in ["s.draft", r#"s.draft ?? """#] {
            for answer in ["", answer] {
                let form = format!("{scope} {value} {answer}");
                let source = PRIVATE_DRAFT
                    .replace("SCOPE", scope)
                    .replace("VALUE", value);
                let plan = compile(&source.replace("ANSWER", answer));
                let mut app = Harness::install(plan, &[1, 2]).await;
                let shown = |app: &Harness, viewer: usize| {
                    let page = app.view(viewer);
                    assert!(!page.refused, "{form}");
                    assert_eq!(page.one("p").text, "Notes", "{form}");
                    page.one("cf-input").value.clone()
                };
                assert_eq!(shown(&app, 0), "", "{form}");
                let other = format!("{:?}", app.view(1));
                app.fire(0, edit("Milk")).await;
                assert_eq!(shown(&app, 0), "Milk", "{form}");
                app.fire(1, click("Next")).await;
                app.reload(1).await;
                assert_eq!(format!("{:?}", app.view(1)), other, "{form}");
                assert!(!app.receives(2, "Milk").await, "{form}");
                // A new tab has no value of the old one. The same tab keeps its own.
                if scope == "PerUser" {
                    app.reload(0).await;
                } else {
                    app.reconnect(0).await;
                }
                assert_eq!(shown(&app, 0), "Milk", "{form}");
                app.fire(0, click("Clear")).await;
                assert_eq!(shown(&app, 0), "", "{form}");
                app.reload(0).await;
                assert_eq!(shown(&app, 0), "", "{form}");
                app.shutdown().await;
            }
        }
    }
}

/// Two people have a text each in the same field of the same page. Each page
/// shows and receives only the text of its own person: when the pages open one
/// directly after the other or at the same time, when one write changes both,
/// and when one of the two people replaces or removes their text.
#[tokio::test]
async fn two_people_with_a_private_text_in_one_field_each_get_only_their_own() {
    let answer = r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#;
    for scope in ["PerSession", "PerUser"] {
        for value in ["s.draft", r#"s.draft ?? """#] {
            for answer in ["", answer] {
                let form = format!("{scope} {value} {answer}");
                let source = PRIVATE_DRAFT
                    .replace("SCOPE", scope)
                    .replace("VALUE", value)
                    .replace("ANSWER", &format!("<i>{{`${{s.turns}}`}}</i>{answer}"));
                let mut app = Harness::install(compile(&source), &[1, 2]).await;
                let check = |app: &mut Harness, turns: &str, own: [&str; 2], others: [&str; 2]| {
                    for viewer in [0, 1] {
                        let page = app.view(viewer);
                        assert!(!page.refused, "{form} {viewer}");
                        assert_eq!(page.one("i").text, turns, "{form} {viewer}");
                        assert_eq!(page.one("cf-input").value, own[viewer], "{form} {viewer}");
                        let other = others[viewer];
                        assert!(!app.received(viewer, other), "{form} {viewer}");
                        assert!(!app.commands_hold(viewer, other), "{form} {viewer}");
                    }
                };
                app.fire(0, edit("Milk")).await;
                check(&mut app, "0", ["Milk", ""], ["Bread", "Milk"]);
                app.fire(1, edit("Bread")).await;
                let (own, others) = (["Milk", "Bread"], ["Bread", "Milk"]);
                check(&mut app, "0", own, others);
                for order in [[0, 1], [1, 0]] {
                    for viewer in order {
                        // A new tab has no `PerSession` text of the old one.
                        if scope == "PerUser" {
                            app.reload(viewer).await;
                        } else {
                            app.reconnect(viewer).await;
                        }
                    }
                    check(&mut app, "0", own, others);
                }
                let stored = scope == "PerUser";
                let received = tokio::join!(
                    app.receives(1, "Milk"),
                    app.receives(2, "Milk"),
                    app.receives(1, "Bread"),
                    app.receives(2, "Bread"),
                );
                assert_eq!(received, (stored, false, false, stored), "{form}");
                app.fire(0, click("Next")).await;
                check(&mut app, "1", own, others);
                app.fire(1, click("Next")).await;
                check(&mut app, "2", own, others);
                app.fire(0, edit("Oats")).await;
                check(&mut app, "2", ["Oats", "Bread"], ["Bread", "Oats"]);
                app.fire(0, click("Clear")).await;
                check(&mut app, "2", ["", "Bread"], ["Bread", "Oats"]);
                app.reconnect(1).await;
                app.reconnect(0).await;
                check(&mut app, "2", ["", "Bread"], ["Bread", "Oats"]);
                app.shutdown().await;
            }
        }
    }
}

#[tokio::test]
async fn a_typed_private_text_is_stored_with_the_label_of_its_field() {
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::{binding::Store, labels::LabelStore, schema::Value as Stored};

    let source = PRIVATE_DRAFT.replace("SCOPE", "PerUser");
    let source = source.replace("VALUE", "s.draft").replace("ANSWER", "");
    let mut app = Harness::install(compile(&source), &[1, 2]).await;
    app.fire(0, edit("Milk")).await;
    let dir = app.stop().await;
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let mut stored = Vec::new();
    for relation in store.read(|s| Ok(s.relations())).unwrap() {
        for row in store.read(|s| s.scan_relation(relation)).unwrap() {
            for (field, value) in &row.fields {
                if *value == Stored::Text("Milk".into()) {
                    let label = labels.class_shape(row.field_labels[field]).unwrap();
                    stored.push((row.owner, label.confidentiality().to_vec()));
                }
            }
        }
    }
    let [(owner, readers)] = stored.as_slice() else {
        panic!("{stored:?}")
    };
    assert_eq!(*owner, installed::id(1));
    let person = commonfabric_core_server::auth::did(owner);
    assert_eq!(*readers, [vec![Atom::User(person)]]);
}

/// Each control has a value of its own. One that only shows the private text
/// stays blank, and the one that edits it keeps the text.
#[tokio::test]
async fn a_control_that_edits_a_private_text_keeps_it_beside_one_that_shows_it() {
    let second = "<cf-textarea value={`${s.draft ?? \"\"}`} />";
    for scope in ["PerSession", "PerUser"] {
        for value in ["s.draft", r#"s.draft ?? """#] {
            let source = PRIVATE_DRAFT
                .replace("SCOPE", scope)
                .replace("VALUE", value);
            let plan = compile(&source.replace("ANSWER", second));
            let mut app = Harness::install(plan, &[1]).await;
            for text in ["Milk", "Milk and tea"] {
                app.fire(0, edit(text)).await;
                app.reconnect(0).await;
                assert_eq!(app.view(0).one("cf-input").value, text, "{scope} {value}");
                assert_eq!(app.view(0).one("cf-textarea").value, "", "{scope} {value}");
            }
            app.shutdown().await;
        }
    }
}

/// A condition can choose the handler of a control. The control shows the text
/// while its handler edits the field, so nobody types over a text unseen.
#[tokio::test]
async fn a_control_shows_its_private_text_while_its_handler_edits_it() {
    let texts = [
        ("Confidential<string, Mine> | undefined", "undefined"),
        (r#"Confidential<Default<string, "">, Mine>"#, r#""""#),
    ];
    for scope in ["PerSession", "PerUser"] {
        for (text, empty) in texts {
            for handlers in [
                "s.turns % 2 ? undefined : edit(s)",
                "s.turns % 2 ? rename(s) : edit(s)",
                "s.turns % 2 === 0 ? edit(s) : undefined",
                "s.turns % 2 === 0 ? edit(s) : rename(s)",
            ] {
                let form = format!("{scope} {text} {handlers}");
                let rename = r#"const rename = handler<{ detail: { value: string } }, Pick<State, "title">>(
  ({ detail }, s) => { s.title = detail.value; }
);
export default"#;
                let source = PRIVATE_DRAFT
                    .replace(
                        "SCOPE<Confidential<string, Mine> | undefined>",
                        &format!("SCOPE<{text}>"),
                    )
                    .replace("s.draft = undefined;", &format!("s.draft = {empty};"))
                    .replace("SCOPE", scope)
                    .replace(
                        "oncf-input={edit(s)}",
                        &format!("oncf-input={{{handlers}}}"),
                    )
                    .replace("export default", rename)
                    .replace("VALUE", "s.draft")
                    .replace("ANSWER", "");
                let mut app = Harness::install(compile(&source), &[1]).await;
                app.fire(0, edit("Milk")).await;
                assert_eq!(app.view(0).one("cf-input").value, "Milk", "{form}");
                for (press, expected) in [("Next", ""), ("Next", "Milk"), ("Clear", "")] {
                    app.fire(0, click(press)).await;
                    assert_eq!(app.view(0).one("cf-input").value, expected, "{form}");
                    app.reconnect(0).await;
                    assert_eq!(app.view(0).one("cf-input").value, expected, "{form}");
                }
                app.shutdown().await;
            }
        }
    }
}

/// A condition can have readers of its own. The control shows each of them their
/// own text, because they may read both the text and the condition.
#[tokio::test]
async fn a_control_shows_its_private_text_to_a_reader_of_its_condition() {
    let reader = |signer| socket::key(signer).did().to_string();
    for scope in ["PerSession", "PerUser"] {
        for value in [
            "s.open ? s.draft : undefined",
            r#"s.open ? s.draft ?? "" : """#,
        ] {
            let form = format!("{scope} {value}");
            let open = format!(
                r#"open: Confidential<Default<boolean, true>, readonly [AnyOf<readonly [User<"{}">, User<"{}">]>]>;
  title:"#,
                reader(1),
                reader(3),
            );
            let source = PRIVATE_DRAFT
                .replace("SCOPE", scope)
                .replace("import { type", "import { type AnyOf, type")
                .replace(
                    "interface State",
                    r#"type User<S> = { type: "https://commonfabric.org/cfc/atom/User"; subject: S };
interface State"#,
                )
                .replacen("title:", &open, 1)
                .replace("VALUE", value)
                .replace("ANSWER", "");
            let mut app = Harness::install(compile(&source), &[1, 3]).await;
            for (viewer, text) in [(0, "Milk"), (1, "Bread")] {
                app.fire(viewer, edit(text)).await;
                for again in [false, true] {
                    if again {
                        app.reconnect(viewer).await;
                    }
                    let page = app.view(viewer);
                    assert!(!page.refused, "{form}");
                    assert_eq!(page.one("p").text, "Notes", "{form}");
                    assert_eq!(page.one("cf-input").value, text, "{form} {viewer}");
                }
            }
            assert!(!app.received(1, "Milk"), "{form}");
            app.shutdown().await;
        }
    }
}

#[tokio::test]
async fn a_private_text_column_only_shows_the_field_its_active_handler_edits() {
    for scope in ["PerSession", "PerUser"] {
        let source = PRIVATE_DRAFT
            .replace("SCOPE", scope)
            .replace("VALUE", "s.draft")
            .replace(
                "ANSWER",
                r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#,
            )
            .replace(
                "interface State {",
                &format!(
                    "interface State {{ other: {scope}<Confidential<string, Mine> | undefined>;"
                ),
            )
            .replace(
                "export default",
                r#"const other = handler<{ detail: { value: string } }, Pick<State, "other">>(
  ({ detail }, s) => { s.other = detail.value; }
);
export default"#,
            )
            .replace(
                "oncf-input={edit(s)}",
                "oncf-input={s.turns % 2 ? other(s) : edit(s)}",
            );
        let mut app = Harness::install(compile(&source), &[1, 2]).await;
        for (viewer, value) in [(0, "Milk"), (1, "Eggs")] {
            app.fire(viewer, edit(value)).await;
            assert_eq!(app.view(viewer).one("cf-input").value, value, "{scope}");
        }
        assert!(app.commands_hold(0, "Milk"));
        assert!(app.commands_hold(1, "Eggs"));
        app.fire(0, click("Next")).await;
        for (viewer, value) in [(0, "Milk"), (1, "Eggs")] {
            assert_eq!(app.view(viewer).one("cf-input").value, "", "{scope}");
            app.reconnect(viewer).await;
            assert_eq!(app.view(viewer).one("cf-input").value, "", "{scope}");
            assert!(!app.commands_hold(viewer, value), "{scope}");
        }
        app.fire(1, click("Next")).await;
        for (viewer, value) in [(0, "Milk"), (1, "Eggs")] {
            assert_eq!(app.view(viewer).one("cf-input").value, value, "{scope}");
            assert!(!app.received(1 - viewer, value), "{scope}");
            assert!(!app.commands_hold(1 - viewer, value), "{scope}");
        }
        app.shutdown().await;
    }
}

/// The renderer hands its commands to the control. They hold the text only
/// while the handler in use edits the field, and nobody else receives it.
#[tokio::test]
async fn a_blank_control_receives_no_command_with_its_private_text() {
    for scope in ["PerSession", "PerUser"] {
        // The server computes the rows of a page with an answer.
        let answer = r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b>"#;
        for (handler, answer) in [("undefined", ""), ("rename(s)", ""), ("rename(s)", answer)] {
            let form = format!("{scope} {handler} {answer}");
            let source = PRIVATE_DRAFT
                .replace(
                    "import { type",
                    "import { type PerSession as Tab, type",
                )
                .replace("SCOPE", scope)
                .replace("turns: Default<number, 0>;", "turns: Default<number, 0>;\n  away: Tab<Default<boolean, false>>;")
                .replace(
                    "export default",
                    r#"const flip = handler<void, Pick<State, "away">>((_, s) => { s.away = !s.away; });
const rename = handler<{ detail: { value: string } }, Pick<State, "title">>(
  ({ detail }, s) => { s.title = detail.value; }
);
export default"#,
                )
                .replace(
                    "oncf-input={edit(s)}",
                    &format!("oncf-input={{s.away ? {handler} : edit(s)}}"),
                )
                .replace("VALUE", "s.draft")
                .replace(
                    "ANSWER",
                    &format!("<button onClick={{flip(s)}}>Flip</button>{answer}"),
                );
            let mut app = Harness::install(compile(&source), &[1, 2]).await;
            app.fire(0, edit("Milk")).await;
            assert_eq!(app.view(0).one("cf-input").value, "Milk", "{form}");
            app.commands_hold(0, "Milk");
            let flipped = app.submit(0, click("Flip"));
            if answer.is_empty() {
                assert_eq!(flipped.predicted.one("cf-input").value, "", "{form}");
            }
            app.settle(flipped).await;
            app.fire(1, click("Next")).await;
            app.reconnect(0).await;
            assert_eq!(app.view(0).one("cf-input").value, "", "{form}");
            assert!(!app.commands_hold(0, "Milk"), "{form}");
            app.fire(0, click("Flip")).await;
            assert_eq!(app.view(0).one("cf-input").value, "Milk", "{form}");
            assert!(app.commands_hold(0, "Milk"), "{form}");
            assert!(!app.received(1, "Milk"), "{form}");
            assert!(!app.commands_hold(1, "Milk"), "{form}");
            app.shutdown().await;
        }
    }
}

/// A handler sets a field of the tab and then reads it. The press takes the
/// value to the server that the field had before. The second page of the pair
/// is served by the directory, which gives the browser no stored field.
#[tokio::test]
async fn a_handler_that_sets_a_field_of_the_tab_and_reads_it_counts_once() {
    let source = r#"
import { type Default, generateText, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Entry { step: number; shown: boolean; title: string }
interface State {
  entries: Default<Entry[], []>;
  total: Default<number, 0>;
  step: PerSession<Default<number, 0>>;
  shown: PerSession<Default<boolean, false>>;
  title?: PerSession<string>;
}
const next = handler<void, State>((_, s) => {
  s.step = s.step + 1;
  s.shown = !s.shown;
  s.title = `${s.title ?? ""}x`;
  s.total = s.total + s.step;
  s.entries.push({ step: s.step, shown: s.shown, title: s.title ?? "" });
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={next(s)}>Next</button><i>{s.step}</i><b>{s.total}</b>
  {s.entries.map((entry) => <p>{entry.step} {entry.shown ? "on" : "off"} {entry.title}</p>)}ANSWER
</main> }));"#;
    let answer = r#"<em>{generateText({ prompt: "" }).result ?? "idle"}</em>"#;
    for (page, answer) in [("engine", ""), ("directory", answer)] {
        let plan = compile(&source.replace("ANSWER", answer));
        let mut app = Harness::install(plan, &[1, 2]).await;
        for press in 1..=2 {
            let answer = app.fire(0, click("Next")).await.outcome;
            assert!(
                matches!(answer, Some(Outcome::Committed { .. })),
                "{page}: {answer:?}"
            );
            assert_eq!(app.view(0).one("i").text, press.to_string(), "{page}");
        }
        // The other person sees what the space has stored.
        assert_eq!(app.view(1).one("b").text, "3", "{page}");
        let entries = texts(app.view(1), "p");
        assert_eq!(entries, ["1 on x", "2 off xx"], "{page}");
        app.shutdown().await;
    }
}

/// A field of the tab names a row that another person has removed. The handler
/// replaces it before it reads it, so the press must not name the removed row.
/// The handler reads no field of the row, so the page can run it.
#[tokio::test]
async fn a_press_replaces_a_field_of_the_tab_that_names_a_removed_row() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Row { name: string }
interface State {
  rows: Default<Row[], []>;
  notes: Default<{ text: string }[], []>;
  chosen?: PerSession<Row>;
}
const add = handler<void, State>((_, s) => {
  s.rows.push({ name: s.rows.length === 0 ? "a" : "b" });
});
const choose = handler<{ row: Row }, State>(({ row }, s) => {
  s.chosen = row;
  s.notes.push({ text: s.chosen === undefined ? "none" : "one" });
});
const remove = handler<{ row: Row }, State>(({ row }, s) => { s.rows.remove(row); });
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button>
  {s.rows.map((row) => <div>
    <button onClick={() => choose(s)({ row })}>Choose</button>
    <button onClick={() => remove(s)({ row })}>Remove</button>
  </div>)}
  {s.notes.map((note) => <p>{note.text}</p>)}
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    app.fire(1, click("Add")).await;
    app.fire(1, click("Add")).await;
    for (viewer, press) in [(0, "Choose"), (1, "Remove"), (0, "Choose")] {
        let answer = app.fire(viewer, click(press).nth(0)).await.outcome;
        assert!(
            matches!(answer, Some(Outcome::Committed { .. })),
            "{press}: {answer:?}"
        );
    }
    assert_eq!(texts(app.view(1), "p"), ["one", "one"]);
    app.shutdown().await;
}

/// The press sets one field and only reads the other. A field that had no value
/// before the press has none on the server either.
#[tokio::test]
async fn a_press_states_each_field_of_the_tab_as_it_was_before_the_handler() {
    let source = r#"
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface State {
  notes: Default<{ text: string }[], []>;
  kept: PerSession<Default<number, 7>>;
  changed: PerSession<Default<number, 1>>;
  first?: PerSession<string>;
}
const note = handler<void, State>((_, s) => {
  const before = s.first ?? "missing";
  s.changed = s.changed * 2;
  s.first = "set";
  s.notes.push({ text: `${s.kept} ${s.changed} ${before} ${s.first ?? ""}` });
});
const begin = handler<void, State>((_, s) => {
  const missing = s.first === undefined;
  if (missing) s.first = "begun";
  s.notes.push({ text: `${missing ? "new" : "old"} ${s.first ?? ""}` });
});
const set = handler<void, State>((_, s) => {
  s.first = "other";
  s.notes.push({ text: s.first === "other" ? "own" : "found" });
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={note(s)}>Note</button><button onClick={begin(s)}>Begin</button>
  <button onClick={set(s)}>Set</button>{s.notes.map((note) => <p>{note.text}</p>)}
</main> }));"#;
    let mut app = Harness::install(compile(source), &[1, 2]).await;
    let notes = |app: &Harness| texts(app.view(1), "p");
    app.fire(0, click("Note")).await;
    app.fire(0, click("Note")).await;
    assert_eq!(notes(&app), ["7 2 missing set", "7 4 set set"]);
    app.reload(0).await;
    app.fire(0, click("Begin")).await;
    app.fire(0, click("Begin")).await;
    app.fire(0, click("Set")).await;
    assert_eq!(notes(&app)[2..], ["new begun", "old begun", "own"]);
    app.shutdown().await;
}

/// CLIENT-53: a handler sets a field of the tab and then calls a verb of another
/// instance, which reads the new value and changes a field of the tab in its own
/// instance. The press takes the values to the server that both fields had
/// before, so each call counts once.
#[tokio::test]
async fn a_handler_that_sets_a_field_of_the_tab_and_calls_a_member_counts_once() {
    let source = MEMBERS
        .replace(
            "import { handler,",
            "import { type PerSession, handler,",
        )
        .replace(
            "interface Pin { pinned: Default<boolean, false> }",
            r#"interface By { by: number }
interface Pin { pinned: Default<boolean, false>; total: Default<number, 0>; seen: PerSession<Default<number, 0>> }"#,
        )
        .replace(
            "handler<void, Pin>((_, s) => { s.pinned = !s.pinned; })",
            "handler<By, Pin>(({ by }, s) => { s.seen = s.seen + by; s.total = s.total + s.seen; })",
        )
        .replace("toggle: Verb<void>", "toggle: Verb<By>")
        .replace(
            r#"<strong>{s.pinned ? "Pinned" : "Note"}</strong>"#,
            "<div><strong>{s.total}</strong><em>{s.seen}</em></div>",
        )
        .replace(
            "interface Reader {",
            "interface Reader { count: PerSession<Default<number, 0>>;",
        )
        .replace(
            "{}>(({item}) => { item.toggle(); })",
            r#"Pick<Reader, "count">>(({item}, s) => {
  s.count = s.count + 1;
  item.toggle({ by: s.count });
  item.toggle({ by: s.count });
})"#,
        )
        .replace("<nav>", "<h1>{s.count}</h1><nav>");
    let mut app = Harness::members(compile(&source), &[1, 2], None).await;
    app.open_parts().await;
    let show = |app: &Harness, tab: usize| {
        let view = app.view(tab);
        ["h1", "em", "strong"].map(|tag| view.all(tag).next().unwrap().text.clone())
    };
    // The calls add 1 and 1, and at the next press 2 and 2.
    for (shown, total) in [(["1", "2", "3"], "3"), (["2", "6", "13"], "13")] {
        let pressed = app.fire(0, click("Note")).await.outcome;
        assert!(
            matches!(pressed, Some(Outcome::Committed { .. })),
            "{pressed:?}"
        );
        assert_eq!(show(&app, 0), shown);
        assert_eq!(show(&app, 1), ["0", "0", total]);
    }
    app.shutdown().await;
}

const FORM_AND_NOTES: &str = r#"
import { handler, pattern, UI, type Default, type InstanceRef, type PatternState, type PerSession } from "@commonfabric/pattern-language";
interface Shown { title: string }
interface Marks { marks: Default<number, 0> }
export const Note = pattern((s: PatternState<Marks>) => ({ title: "Note", [UI]: <p>{s.marks}</p> }));
interface Draft { draft: PerSession<Default<string, "Nothing typed">> }
const Form = pattern((s: PatternState<Draft>) => ({ [UI]: <i>{s.draft}</i> }));
interface State { count: Default<number, 0>; notes: Default<{ note: InstanceRef<Shown> }[], []> }
const make = handler<void, State>((_, s) => {
  const note: InstanceRef<Shown> = Note({});
  s.notes.push({ note });
  s.count += 1;
});
export default pattern((s: PatternState<State>) => ({ make: make(s), [UI]: <div>
  <h1>{s.count}</h1><Form/><button type="button" onClick={make(s)}>Make</button>
  {s.notes.map(({ note }) => <section>{note}</section>)}
</div> }));
"#;

/// The form and button work even when the browser lacks the note's marks.
#[tokio::test]
async fn a_page_with_a_form_stays_beside_the_instances_that_it_shows() {
    show_notes(FORM_AND_NOTES, "0").await;
}

/// Only another export needs the marks. The selected view can draw (CLIENT-41).
#[tokio::test]
async fn a_page_with_a_form_shows_a_member_view_that_needs_no_state() {
    let source = FORM_AND_NOTES.replace(
        "[UI]: <p>{s.marks}</p>",
        "marks: s.marks, [UI]: <p>Fixed</p>",
    );
    show_notes(&source, "Fixed").await;
}

async fn show_notes(source: &str, expected: &str) {
    let compiled = compile(source);
    let lock = compiled.updated_lock.clone();
    let app = Harness::install(compiled, &[1, 2]).await;
    // The handler makes the instance from the saved source. The server starts
    // again, so that the pages open after it was saved.
    socket::save_pattern(app.addr, installed::id(7), &lock, 1, source).await;
    let mut app = app.restart(compile(source), &[1, 2]).await;
    let shows = |view: &View, count: usize| {
        view.one("h1").text == count.to_string()
            && view.one("i").text == "Nothing typed"
            && view.all("section").count() == count
    };
    for count in 1..3 {
        app.fire(0, click("Make")).await;
        for viewer in 0..2 {
            app.wait(viewer, |view| shows(view, count)).await;
            let signer = viewer as u8 + 1;
            let notes = socket::part_rows(&app.first(signer).await);
            assert_eq!(notes.len(), count);
            for note in notes {
                let page = app.open_part(note, signer).await.unwrap();
                assert_eq!(app.view(page).one("p").text, expected);
            }
        }
    }
    app.reload(1).await;
    assert!(shows(app.view(1), 2));
    app.shutdown().await;
}
