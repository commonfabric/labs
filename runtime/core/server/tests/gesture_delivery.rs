//! Gesture delivery from compiled TSX through mounted row-client listeners.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod support;

use commonfabric_core_abi::event_arguments;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::{Reference, Value};
use commonfabric_core_ir::plan::{
    Prediction, TemplateNode, decode_executable, encode_executable, executable_hash,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::protocol::Outcome;
use serde_json::json;
use support::gesture::*;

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

async fn check_counter(source: &str) {
    let mut app = Harness::install(compile(source), &[1, 2]).await;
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
    assert_eq!(result.broadcasts, 1);
    assert_eq!(live, ["1", "1"]);
    assert_eq!(reloaded, "1");
}

#[tokio::test]
async fn exported_click_commits_broadcasts_and_survives_reload() {
    check_counter(COUNTER).await;
}

#[tokio::test]
#[ignore = "P0 Item #1: UI-only non-returned handler writing PerSpace currently drops server event"]
async fn ui_only_shared_click_reaches_server() {
    let (before, after) = COUNTER.split_once("return { bump,").unwrap();
    check_counter(&format!("{before}return {{{after}")).await;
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
  return { save, [UI]: <div>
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

fn publish(text: &str) -> Gesture<'_> {
    on("cf-input", "cf-submit", json!({"value":text}))
}

#[tokio::test]
async fn mixed_write_clears_committed_draft_and_preserves_refused_draft() {
    check_publication(compile(EDITOR), false).await;
}

#[tokio::test]
async fn predicted_publication_rolls_back_to_the_losing_draft() {
    // The compiler emits ConfirmedOnly. Exercise the browser's optional
    // prediction mask on the same executable, verified again at installation.
    let mut compiled = compile(EDITOR);
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    for t in plan.templates.values_mut() {
        if let TemplateNode::Element { children, .. } = &mut t.root {
            for child in children {
                if let TemplateNode::Component { events, .. } = child
                    && let Some(event) = events.get_mut(&"cf-submit".into())
                {
                    event.prediction = Prediction::Predict {
                        holes: t.holes.keys().copied().collect(),
                    };
                }
            }
        }
    }
    compiled.plan_hash = executable_hash(&plan).unwrap().0;
    compiled.plan_bytes = encode_executable(&plan).unwrap();
    check_publication(compiled, true).await;
}

async fn check_publication(compiled: CompiledPlan, predict: bool) {
    let mut app = Harness::install(compiled, &[1, 2]).await;
    app.fire(0, edit("editing")).await;
    app.fire(1, edit("second")).await;
    assert_eq!(app.view(0).one("cf-input").value, "editing");
    assert_eq!(app.view(1).one("cf-input").value, "second");

    // Both clients submit before ownership is decided. The first commit
    // makes the second pending write unauthorized at its durable prefix.
    let second = app.submit(1, publish("second"));
    assert!(second.event.is_some());
    assert_eq!(
        second.predicted.one("cf-input").value,
        if predict { "" } else { "second" }
    );
    assert_eq!(
        second.predicted.one("p").text,
        if predict { "second" } else { "" }
    );
    let first = app.fire(0, publish("first")).await;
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
  return { bump, [UI]: <div>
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
  return { insert, bump, [UI]: <div>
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
