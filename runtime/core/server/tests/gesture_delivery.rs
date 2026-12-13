//! Gesture delivery from compiled TSX through mounted row-client listeners.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod support;

use commonfabric_core_abi::event_arguments;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::{Reference, Value};
use commonfabric_core_ir::plan::decode_executable;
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
async fn ui_only_shared_click_reaches_server() {
    let (before, after) = COUNTER.split_once("return { bump,").unwrap();
    check_counter(&format!("{before}return {{{after}"), false).await;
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
                reason: commonfabric_core_server::protocol::ReasonClass::NotFound
                    .name()
                    .encode_utf16()
                    .collect()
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

fn publish(text: &str) -> Gesture<'_> {
    on("cf-input", "cf-submit", json!({"value":text}))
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
async fn t_data_24_t_label_33_personal_roots_and_shared_gestures() {
    personal_roots(false).await;
}

#[tokio::test]
async fn t_data_24_t_label_33_homes_on_a_second_server() {
    personal_roots(true).await;
}

async fn personal_roots(split: bool) {
    let home = compile(
        r#"
import {pattern,UI,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State { name:Default<string,"Guest"> }
const a=handler<void,State>((_,s)=>{s.name="Alice";});
const b=handler<void,State>((_,s)=>{s.name="Bob";});
const c=handler<void,State>((_,s)=>{s.name="Alicia";});
export const Home=pattern((s:PatternState<State>)=>({
profile:{name:s.name},[UI]:<div><span>{s.name}</span><button onClick={a(s)}>A</button><button onClick={b(s)}>B</button><button onClick={c(s)}>C</button></div>
}));
"#,
    );
    let sheet = compile(
        r#"
import {pattern,UI,handler,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
interface Profile { name:string }
interface State { mine:Wish<Profile,"home","profile">; written:Default<string,""> }
const copy=handler<{principal:string},State>((_,s)=>{s.written=s.mine.name;});
export const Sheet=pattern((s:PatternState<State>)=>{
  const save=copy(s);
  return {[UI]:<div>
    <span>{s.mine.name}</span><p>{s.written}</p>
    <button onClick={()=>save({principal:"Alice"})}>Copy</button>
  </div>};
});
"#,
    );
    let mut app = Harness::with_home(sheet, &[1, 2], Some(&home), split).await;
    let a = app.open_home(1, &home).await;
    let b = app.open_home(2, &home).await;
    app.change_home(a, 0, click("A")).await;
    app.change_home(b, 1, click("B")).await;
    assert_eq!(app.view(0).one("span").text, "Alice");
    assert_eq!(app.view(1).one("span").text, "Bob");
    app.change_home(a, 0, click("C")).await;
    assert_eq!(app.view(0).one("span").text, "Alicia");
    assert_eq!(app.view(1).one("span").text, "Bob");
    for (actor, name) in [(1, "Bob"), (0, "Alicia")] {
        let delivery = app.fire(actor, click("Copy")).await;
        assert!(matches!(delivery.outcome, Some(Outcome::Committed { .. })));
        assert_eq!(app.view(actor).one("p").text, name);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn t_label_33_unverified_offer_shows_chooser_and_stops_handler() {
    let home = compile(
        r#"
import {pattern,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Input { name:Default<string,"Alice"> }
export const Home=pattern((s:PatternState<Input>)=>({profile:{name:s.name},[UI]:<p>{s.name}</p>}));
"#,
    );
    let sheet = compile(
        r#"
import {pattern,UI,handler,type PatternState,type Default,type Wish,type CurrentPrincipal,type RequiresIntegrity} from "@commonfabric/pattern-language";
interface Profile { name:string }
type Mine=RequiresIntegrity<Profile,readonly [{kind:"represents-principal";subject:CurrentPrincipal}]>;
interface Input { mine?:Wish<Mine,"home","profile">; written:Default<string,"untouched"> }
const copy=handler<void,Input>((_,s)=>{s.written=s.mine===undefined?"ran":s.mine.name;});
export const Sheet=pattern((s:PatternState<Input>)=>({
[UI]:<div><span>{s.mine===undefined?"Choose":s.mine.name}</span><p>{s.written}</p><button onClick={copy(s)}>Copy</button></div>
}));
"#,
    );
    let mut app = Harness::with_home(sheet, &[2], Some(&home), false).await;
    assert_eq!(app.view(0).one("span").text, "Choose");
    let delivery = app.fire(0, click("Copy")).await;
    assert!(matches!(delivery.outcome, Some(Outcome::Refused { .. })));
    assert_eq!(app.view(0).one("p").text, "untouched");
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

#[tokio::test]
async fn t_label_33_home_confidentiality_follows_the_value_to_a_shared_write() {
    for private in [false, true] {
        let home=compile(&r#"
import {pattern,UI,type PatternState,type Default,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Secret=Confidential<Default<string,"Pear">, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface Input { choice: OFFER }
export const Root=pattern((s:PatternState<Input>)=>({choice:s.choice,[UI]:<p>{s.choice}</p>}));
"#.replace("OFFER",if private{"Secret"}else{r#"Default<string,"Pear">"#}));
        let sheet = compile(
            r#"
import {pattern,UI,handler,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
interface Input { choice:Wish<string,"home","choice">; written:Default<string,"untouched"> }
const copy=handler<void,Input>((_,s)=>{s.written=s.choice;});
export const Sheet=pattern((s:PatternState<Input>)=>({
[UI]:<div><span>{s.choice}</span><p>{s.written}</p><button onClick={copy(s)}>Copy</button></div>
}));
"#,
        );
        let mut app = Harness::with_home(sheet, &[1, 2], Some(&home), false).await;
        assert_eq!(app.view(0).one("span").text, "Pear");
        let result = app.fire(0, click("Copy")).await;
        if private {
            assert!(matches!(result.outcome, Some(Outcome::Refused { .. })));
            assert_eq!(app.view(1).one("p").text, "untouched");
        } else {
            assert!(matches!(result.outcome, Some(Outcome::Committed { .. })));
            assert_eq!(app.view(1).one("p").text, "Pear");
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn t_data_24_owner_designation_refreshes_an_open_wisher() {
    let home = compile(
        r#"
import {pattern,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Input { choice:Default<string,"Pear"> }
export const Root=pattern((s:PatternState<Input>)=>({choice:s.choice,[UI]:<p>{s.choice}</p>}));
"#,
    );
    let sheet = compile(
        r#"
import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Input { choice:Wish<string,"home","choice"> }
export const Sheet=pattern((s:PatternState<Input>)=>({[UI]:<p>{isReady(s.choice)?s.choice:"missing"}</p>}));
"#,
    );
    let mut app = Harness::with_home(sheet, &[2], Some(&home), false).await;
    let owner = app.open_home(2, &home).await;
    assert_eq!(app.view(0).one("p").text, "Pear");
    assert!(matches!(
        app.designate_current(owner, 1, false).await,
        Outcome::Committed { .. }
    ));
    app.receive_change(0).await;
    assert_eq!(app.view(0).one("p").text, "missing");
    assert!(matches!(
        app.designate_current(owner, 2, true).await,
        Outcome::Committed { .. }
    ));
    app.receive_change(0).await;
    assert_eq!(app.view(0).one("p").text, "Pear");
    assert!(matches!(
        app.designate_current(owner, 1, false).await,
        Outcome::Committed { .. }
    ));
    app.reload(0).await;
    assert_eq!(app.view(0).one("p").text, "Pear");
    app.shutdown().await;
}
