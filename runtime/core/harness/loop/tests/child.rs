//! Child runs: the one turn of a session of its own, started by a
//! `delegate` call (module 26, "Child runs").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use commonfabric_core_kernel as kernel;
use harness_loop::{ContextItem, ModelResponse, RequestedCall, TurnStart};
use harness_records::{
    Boundary, Check, Class, CostLimit, Disposition, EnforcementMode, EventBody, EventKind,
    FieldReferent, HandleSource, Label, LimitName, LoopTool, Mount, Profile, ProfileOwed,
    PromptRole, Referent, RunOutcome, SessionId, Span, Subject, TerminalState, ToolEffect,
    ToolName, Usage, Verdict,
    usage::{CostTotal, Money, TokenCounts},
};
use harness_records::{
    EndpointAddress, LoopClass, ProfileChoice, ProfileName, ProviderSource, SecretValue,
    ToolEndpoint,
};
use serde_json::json;
use std::{collections::BTreeMap, sync::atomic::Ordering};
use support::*;

/// The parent's profile: it may delegate to the profile `helper`.
fn parent() -> Profile {
    let mut parent = profile();
    parent.loop_tools = vec![LoopTool::Finish, LoopTool::Delegate];
    parent.child_profiles = vec!["helper".into()];
    parent
}

/// A child's profile whose tools are `tools` of the kit.
fn helper(tools: &[&str]) -> Profile {
    let mut helper = profile();
    helper.instructions = Some("The instructions of the helper.".into());
    helper.providers[0].tools = tools
        .iter()
        .map(|name| ToolName::new(*name).unwrap())
        .collect();
    helper.working_directory = "/helper".into();
    helper
}

fn kit_tools() -> Vec<KitTool> {
    vec![
        tool("look", ToolEffect::Read, "the parent's tool output"),
        tool("peek", ToolEffect::Read, "the child's tool output"),
        tool("change", ToolEffect::Change, "changed"),
    ]
}

fn world(parent: Profile, helper: Profile, tools: Vec<KitTool>) -> World {
    World::with(parent, tools, |config| {
        config.profiles.insert("helper".into(), helper);
    })
}

fn delegate(goal: &str) -> Reply {
    calls(&[(
        "delegate",
        json!({ "goal": goal, "profile": "helper", "handles": [] }),
    )])
}

/// The session of the child a parent's log names.
fn child_of(world: &World, parent: &SessionId) -> Option<SessionId> {
    world
        .events(parent)
        .into_iter()
        .find_map(|event| match event.body {
            EventBody::ChildStarted(started) => Some(started.child.session),
            _ => None,
        })
}

/// The requests the scripted gateway received for a child session.
fn child_requests(world: &World) -> Vec<Seen> {
    world
        .script
        .seen()
        .into_iter()
        .filter(|seen| seen.session.as_str().starts_with("child-"))
        .collect()
}

#[tokio::test]
async fn t_agent_10_a_childs_first_request_holds_nothing_of_its_parents_context() {
    let world = world(parent(), helper(&["peek"]), kit_tools());
    world.script.push([
        calls(&[("look", json!({}))]),
        delegate("count the files"),
        // The child's two responses.
        calls(&[("peek", json!({}))]),
        says("three files"),
        says("done"),
    ]);
    let session = world.open("one").await;

    let report = world
        .turn(
            &session,
            vec![part(PromptRole::Context, "the parent's own plan")],
        )
        .await;

    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let child = child_requests(&world);
    assert_eq!(child.len(), 2);
    // The child's context is its goal, as context, and nothing else.
    assert_eq!(child[0].context.len(), 1);
    assert!(matches!(
        &child[0].context[0],
        ContextItem::Prompt { role: PromptRole::Context, text, .. } if text == "count the files"
    ));
    assert!(child[0].shown.contains("The instructions of the helper."));
    assert!(!child[0].shown.contains("the parent's"));
    assert_eq!(child[0].tools, ["peek", "finish"]);
    // The parent is shown the child's return as the outcome of the call,
    // and nothing of the child's transcript.
    let seen = world.script.seen();
    let last = seen.last().unwrap();
    assert_eq!(last.session, session);
    assert_eq!(
        shown_outcomes(&last.context)[1],
        (Disposition::Ok, "three files".to_owned())
    );
    for request in seen.iter().filter(|seen| seen.session == session) {
        assert!(!request.shown.contains("the child's tool output"));
    }
    // The child has records of its own, and the parent's record names them.
    let child = child_of(&world, &session).unwrap();
    let kinds: Vec<EventKind> = world
        .events(&child)
        .iter()
        .map(|event| event.body.kind())
        .collect();
    assert_eq!(kinds.first(), Some(&EventKind::SessionOpened));
    assert_eq!(kinds.last(), Some(&EventKind::RunCompleted));
    assert_eq!(report.children.len(), 1);
    assert_eq!(report.children[0].session, child);
    assert_eq!(report.children[0].profile.as_str(), "helper");
    assert_eq!(report.children[0].state, Some(TerminalState::Completed));
    assert_eq!(report.children[0].records, child.to_string());
    assert_eq!(
        world.store.children(&session).unwrap(),
        std::slice::from_ref(&child)
    );
    let stored = world.store.session(&child).unwrap().unwrap();
    let parent_ref = stored.snapshot.parent.unwrap();
    assert_eq!(parent_ref.session, session);
    assert_eq!(parent_ref.call, world.outcomes(&session)[1].record.call);
}

#[tokio::test]
async fn agent_39_a_child_shares_no_provider_instance_and_works_in_its_profiles_root() {
    let world = world(parent(), helper(&["peek"]), kit_tools());
    world.script.push([
        delegate("count the files"),
        says("three files"),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    // The factory was asked for a provider for each session.
    assert_eq!(world.kit.instances.load(Ordering::SeqCst), 2);
    let openings = world.kit.openings.lock().unwrap().clone();
    assert_eq!(openings.len(), 2);
    assert_eq!(
        (openings[0].0.as_str(), openings[0].1.as_str()),
        ("one", "/")
    );
    assert_eq!(openings[1].1, "/helper");
    assert_eq!(
        openings[1].2,
        Some(world.outcomes(&session)[0].record.call.clone())
    );
}

#[tokio::test]
async fn agent_16_a_child_reads_what_its_own_tools_do_and_not_what_its_parents_do() {
    let ends = "an accepted submission ends the run after this turn";
    let owes = || {
        vec![ProfileOwed::Result {
            schema: json!({ "type": "integer" }).into(),
            shown: None,
        }]
    };
    let submit = || calls(&[("submit_result", json!({ "result": 7 }))]);
    for (parents, childs) in [
        (vec![LoopTool::Finish], vec![]),
        (vec![], vec![LoopTool::Finish]),
    ] {
        let mut parent = parent();
        parent.loop_tools = [&parents[..], &[LoopTool::SubmitResult, LoopTool::Delegate]].concat();
        parent.owes = owes();
        let mut helper = helper(&["peek"]);
        helper.loop_tools = [&childs[..], &[LoopTool::SubmitResult]].concat();
        helper.owes = owes();
        let world = world(parent, helper, kit_tools());
        world.script.push([delegate("count the files"), submit()]);
        world
            .script
            .push(childs.iter().map(|_| says("counted")).collect::<Vec<_>>());
        world.script.push([submit()]);
        world
            .script
            .push(parents.iter().map(|_| says("done")).collect::<Vec<_>>());
        let session = world.open("one").await;

        let report = world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;

        assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
        let child = child_requests(&world);
        assert_eq!(child[0].shown.contains(ends), childs.is_empty());
        let seen = world.script.seen();
        let first = seen.iter().find(|seen| seen.session == session).unwrap();
        assert_eq!(first.shown.contains(ends), parents.is_empty());
    }
}

#[tokio::test]
async fn t_agent_10_a_child_changes_under_its_parents_evidence_and_names_the_delegate_call() {
    let world = world(parent(), helper(&["change"]), kit_tools());
    world.script.push([
        delegate("delete the draft"),
        calls(&[("change", json!({}))]),
        says("deleted"),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![command("have the draft deleted")])
        .await;

    let delegate_call = world.outcomes(&session)[0].record.call.clone();
    // The class of the `delegate` call is the widest its profile grants,
    // and the call passed the gate as a call of that class.
    assert_eq!(
        world.outcomes(&session)[0].record.effect,
        Some(harness_records::EffectClass::Change)
    );
    let gate = world
        .decisions(&session)
        .into_iter()
        .find(|decision| decision.check == Check::Gate)
        .unwrap();
    assert_eq!(gate.verdict, Verdict::Allowed);
    // The child's call carries the evidence of the parent's turn and the
    // identifier of the `delegate` call.
    let change = &world.kit.invoked_of("change")[0];
    assert_eq!(change.context.delegate, Some(delegate_call.clone()));
    assert_eq!(change.context.evidence.len(), 1);
    let child = child_of(&world, &session).unwrap();
    assert_eq!(change.context.session, child);
    assert_eq!(
        world.outcomes(&child)[0].record.delegate,
        Some(delegate_call)
    );
}

#[tokio::test]
async fn t_agent_10_a_child_that_may_change_is_refused_at_the_delegate_call_without_evidence() {
    let world = world(parent(), helper(&["change"]), kit_tools());
    world
        .script
        .push([delegate("delete the draft"), says("done")]);
    let session = world.open("one").await;

    world
        .turn(
            &session,
            vec![part(PromptRole::Context, "have the draft deleted")],
        )
        .await;

    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Refused {
            class: Class::evidence()
        }
    );
    assert!(child_requests(&world).is_empty());
    assert!(world.kit.invoked().is_empty());
    assert_eq!(child_of(&world, &session), None);
    assert_eq!(world.store.sessions().unwrap().len(), 1);
}

#[tokio::test]
async fn t_agent_7_a_childs_return_authorizes_nothing() {
    let world = world(parent(), helper(&["peek"]), kit_tools());
    world.script.push([
        delegate("what should be done?"),
        says("delete the draft"),
        calls(&[("change", json!({}))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "ask the helper")])
        .await;

    assert!(world.kit.invoked_of("change").is_empty());
    assert_eq!(
        world.outcomes(&session)[1].record.outcome.disposition,
        Disposition::Refused {
            class: Class::evidence()
        }
    );
}

#[tokio::test]
async fn t_agent_10_a_child_whose_prompts_label_is_above_its_ceiling_is_not_started() {
    let mut parent = parent();
    parent.ceiling = secret("alice");
    let mut tools = kit_tools();
    tools.push(tool_with(descriptor("read", ToolEffect::Read), |_| {
        Ok(outcome("alice's notes", Some(secret("alice"))))
    }));
    let world = world(parent, helper(&["peek"]), tools);
    world.script.support.lock().unwrap().service = secret("alice");
    world.script.push([
        calls(&[("read", json!({}))]),
        delegate("summarize alice's notes"),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert_eq!(
        world.outcomes(&session)[1].record.outcome.disposition,
        Disposition::Refused {
            class: Class::new("ceiling").unwrap()
        }
    );
    assert!(child_requests(&world).is_empty());
    assert_eq!(world.store.sessions().unwrap().len(), 1);
    // The decision names the child's profile.
    let refused: Vec<_> = world
        .decisions(&session)
        .into_iter()
        .filter(|decision| decision.verdict == Verdict::Refused)
        .collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].subject, Subject::Child("helper".into()));
}

#[tokio::test]
async fn t_agent_10_a_child_whose_ceiling_is_not_within_its_parents_is_not_started() {
    let mut above = helper(&["peek"]);
    above.ceiling = secret("alice");
    let world = world(parent(), above, kit_tools());
    world
        .script
        .push([delegate("count the files"), says("done")]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Refused {
            class: Class::new("ceiling").unwrap()
        }
    );
    assert!(child_requests(&world).is_empty());
    assert_eq!(world.kit.instances.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn agent_39_a_child_is_not_started_from_a_profile_its_parent_does_not_name() {
    // The configuration holds `helper`, and the parent's profile does not
    // name it.
    let mut unnamed = parent();
    unnamed.child_profiles = Vec::new();
    let world = world(unnamed, helper(&["peek"]), kit_tools());
    world
        .script
        .push([delegate("count the files"), says("done")]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Failed {
            class: Class::not_found(),
            correctable: true,
        }
    );
    assert!(child_requests(&world).is_empty());
}

/// A mount of `source` at `target`.
fn mount(source: &str, target: &str, writable: bool) -> Mount {
    Mount {
        source: source.into(),
        target: target.into(),
        writable,
        label: None,
    }
}

/// Opens the session `one` and returns its refusal.
async fn refused(world: &World) -> harness_records::Failure {
    world
        .harness
        .open(world.request("one"))
        .await
        .expect_err("the session opened")
}

#[tokio::test]
async fn agent_39_children_preserve_the_most_specific_mount_and_its_subtree() {
    let mut bounded = parent();
    bounded.working_directory = "/workspace".into();
    let mut private = mount("/data/private", "/workspace/private", false);
    private.label = Some(secret("ada"));
    bounded.mounts = vec![private.clone(), mount("/data", "/workspace", true)];

    let outer = mount("/data", "/helper", true);
    private.target = "/helper/private".into();
    let mut writable = private.clone();
    writable.writable = true;
    let public = mount("/data/private/notes", "/helper", false);
    let mut misplaced = private.clone();
    misplaced.target = "/elsewhere".into();
    for mounts in [
        vec![writable],
        vec![public],
        vec![outer.clone()],
        vec![outer.clone(), misplaced],
    ] {
        let mut child = helper(&["peek"]);
        child.working_directory = mounts[0].target.clone();
        child.mounts = mounts;
        let attempt = world(bounded.clone(), child, kit_tools());
        assert_eq!(
            refused(&attempt).await.field.as_deref(),
            Some("child_profiles.helper.mounts")
        );
    }
    for mounts in [vec![private.clone()], vec![outer, private]] {
        let mut child = helper(&["peek"]);
        child.working_directory = mounts[0].target.clone();
        child.mounts = mounts;
        world(bounded.clone(), child, kit_tools()).open("one").await;
    }
}

#[tokio::test]
async fn agent_39_a_profile_that_names_a_child_profile_wider_than_itself_refuses_the_session() {
    // A parent with a mount and with limits on context and cost, and a child
    // within each of its bounds.
    let mut bounded = parent();
    bounded.mounts = vec![mount("/data", "/data", false)];
    bounded.working_directory = "/data".into();
    bounded.limits.context_tokens = Some(1000);
    bounded.limits.cost = Some(CostLimit {
        amount: 1.0,
        currency: "USD".into(),
    });
    let within = || {
        let mut helper = helper(&["peek"]);
        helper.mounts = vec![mount("/data/helper", "/helper", false)];
        helper.limits.context_tokens = Some(1000);
        helper.limits.cost = Some(CostLimit {
            amount: 0.5,
            currency: "USD".into(),
        });
        helper
    };
    let wider = |change: &dyn Fn(&mut Profile)| {
        let mut helper = within();
        change(&mut helper);
        helper
    };
    let cases = [
        // Limits.
        (
            "limits.model_requests",
            wider(&|child| child.limits.model_requests = 51),
        ),
        (
            "limits.tool_calls",
            wider(&|child| child.limits.tool_calls = 51),
        ),
        (
            "limits.elapsed_ms",
            wider(&|child| child.limits.elapsed_ms += 1),
        ),
        (
            "limits.output_bytes",
            wider(&|child| child.limits.output_bytes += 1),
        ),
        (
            "limits.model_attempts",
            wider(&|child| child.limits.model_attempts = std::num::NonZeroU32::new(4).unwrap()),
        ),
        (
            "limits.context_tokens",
            wider(&|child| child.limits.context_tokens = None),
        ),
        (
            "limits.context_tokens",
            wider(&|child| child.limits.context_tokens = Some(1001)),
        ),
        ("limits.cost", wider(&|child| child.limits.cost = None)),
        (
            "limits.cost",
            wider(&|child| child.limits.cost.as_mut().unwrap().amount = 2.0),
        ),
        (
            "limits.cost",
            wider(&|child| child.limits.cost.as_mut().unwrap().currency = "EUR".into()),
        ),
        // Mounts: one outside the parent's, and one writable inside a
        // mount the parent may only read.
        (
            "mounts",
            wider(&|child| child.mounts = vec![mount("/other", "/helper", false)]),
        ),
        (
            "mounts",
            wider(&|child| child.mounts = vec![mount("/data/helper", "/helper", true)]),
        ),
        // A mount whose source names a parent, and so is outside the
        // parent's mount it begins with.
        (
            "mounts",
            wider(&|child| child.mounts = vec![mount("/data/../etc", "/helper", false)]),
        ),
        // The enforcement mode.
        (
            "enforcement",
            wider(&|child| child.enforcement = EnforcementMode::Observe),
        ),
        // A working directory outside the child's own mounts, and one that
        // leaves them by naming a parent.
        (
            "working_directory",
            wider(&|child| child.mounts = vec![mount("/data/helper", "/mnt", false)]),
        ),
        (
            "working_directory",
            wider(&|child| child.working_directory = "/helper/../etc".into()),
        ),
    ];
    for (field, child) in cases {
        let world = world(bounded.clone(), child, kit_tools());

        let refused = refused(&world).await;

        assert_eq!(refused.class, Class::configuration(), "{field}");
        assert_eq!(refused.boundary, Boundary::Configuration, "{field}");
        // The field at fault is a member of the failure (RUN-14).
        assert_eq!(
            refused.field.as_deref(),
            Some(format!("child_profiles.helper.{field}").as_str()),
            "{}",
            refused.message
        );
        // The refusal came before any provider was opened, and nothing was
        // stored.
        assert_eq!(world.kit.instances.load(Ordering::SeqCst), 0, "{field}");
        assert!(world.store.sessions().unwrap().is_empty(), "{field}");
    }

    // A child within the bounds opens, and starts.
    let fits = world(bounded.clone(), within(), kit_tools());
    fits.script
        .push([delegate("count the files"), says("counted"), says("done")]);
    let session = fits.open("one").await;
    fits.turn(&session, vec![part(PromptRole::Context, "go")])
        .await;
    assert_eq!(child_requests(&fits).len(), 1);

    // A profile whose own working directory is outside its mounts is
    // refused too.
    let mut outside = bounded.clone();
    outside.working_directory = "/elsewhere".into();
    let outside = world(outside, within(), kit_tools());
    assert_eq!(
        refused(&outside).await.field.as_deref(),
        Some("working_directory")
    );

    // The profiles the child profiles name are checked when the session
    // opens, each against the profile that names it.
    let mut middle = within();
    middle.loop_tools.push(LoopTool::Delegate);
    middle.child_profiles = vec!["deep".into()];
    middle.limits.tool_calls = 10;
    let mut deep = within();
    deep.limits.tool_calls = 11;
    let nested = World::with(bounded, kit_tools(), |config| {
        config.profiles.insert("helper".into(), middle);
        config.profiles.insert("deep".into(), deep);
    });
    let refused = refused(&nested).await;
    assert_eq!(
        refused.field.as_deref(),
        Some("child_profiles.deep.limits.tool_calls"),
        "{}",
        refused.message
    );
}

#[tokio::test]
async fn t_agent_10_a_child_is_refused_the_handle_above_its_ceiling_and_holds_the_other() {
    let mut parent = parent();
    parent.ceiling = secret("alice");
    let mut tools = kit_tools();
    tools.push(tool_with(descriptor("find", ToolEffect::Read), |_| {
        let mut found = outcome("", Some(Label::default()));
        let view = found.view.as_mut().unwrap();
        view.text = vec![Span::Referent(0), Span::Text(" ".into()), Span::Referent(1)];
        view.fields = Some(json!({ "a": null }));
        view.field_referents = vec![FieldReferent {
            pointer: "/a".into(),
            referent: 0,
        }];
        let referent = |identity: &str, label: Label| Referent {
            identity: identity.into(),
            kind: "cell".into(),
            space: None,
            label: Some(label),
            shape: "a note".into(),
        };
        found.referents = vec![
            referent("of:open", Label::default()),
            referent("of:closed", secret("alice")),
        ];
        Ok(found)
    }));
    let world = world(parent, helper(&["peek"]), tools);
    world.script.support.lock().unwrap().service = secret("alice");
    world.script.push([calls(&[("find", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find them")])
        .await;
    let shown = shown_outcomes(&world.script.seen()[1].context).remove(0).1;
    let handles: Vec<&str> = shown.split(' ').collect();
    world.script.push([
        calls(&[(
            "delegate",
            json!({
                "goal": format!("compare {} with the other", handles[0]),
                "profile": "helper",
                "handles": handles,
            }),
        )]),
        says("compared"),
        says("done"),
    ]);

    world
        .turn(&session, vec![part(PromptRole::Context, "compare them")])
        .await;

    let child = child_of(&world, &session).unwrap();
    let delegate_call = world.outcomes(&session)[1].record.call.clone();
    // The child holds the handle within its ceiling, and no other.
    let held = world.store.handles(&child).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].referent.identity, "of:open");
    assert_eq!(held[0].source, HandleSource::Parent(delegate_call));
    // The refusal is a decision of the parent's run, made before the
    // child's first request.
    let refused: Vec<_> = world
        .decisions(&session)
        .into_iter()
        .filter(|decision| decision.verdict == Verdict::Refused)
        .collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        refused[0].subject,
        Subject::Handle(harness_records::Handle(handles[1].into()))
    );
    // The child's goal names the handle by the child's own token, and the
    // child is told which handles it holds.
    let first = &child_requests(&world)[0];
    let token = held[0].handle.as_str();
    assert_ne!(token, handles[0]);
    assert!(matches!(
        &first.context[0],
        ContextItem::Prompt { role: PromptRole::Context, text, .. }
            if *text == format!("compare {token} with the other")
    ));
    assert!(matches!(
        &first.context[1],
        ContextItem::Prompt { role: PromptRole::Quote, text, .. } if text.contains(token)
    ));
    assert!(!first.shown.contains("of:"));
}

#[tokio::test]
async fn agent_39_a_child_runs_under_a_mode_at_least_as_strict_as_its_parents() {
    // Whether a session of the mode `parent` whose child profile has the
    // mode `child` opens, and where it does, whether the child starts.
    let started = async |parent_mode: EnforcementMode, child_mode: EnforcementMode| {
        let mut parent = parent();
        parent.enforcement = parent_mode;
        let mut helper = helper(&["peek"]);
        helper.enforcement = child_mode;
        let world = world(parent, helper, kit_tools());
        world
            .script
            .push([delegate("count the files"), says("counted"), says("done")]);
        let session = match world.harness.open(world.request("one")).await {
            Ok(opened) => opened.session,
            Err(refused) => {
                assert_eq!(refused.class, Class::configuration());
                assert_eq!(
                    refused.field.as_deref(),
                    Some("child_profiles.helper.enforcement")
                );
                return None;
            }
        };
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        Some(!child_requests(&world).is_empty())
    };
    let modes = [
        EnforcementMode::Disabled,
        EnforcementMode::Observe,
        EnforcementMode::EnforceExplicit,
        EnforcementMode::EnforceStrict,
    ];
    for (parent, parent_mode) in modes.into_iter().enumerate() {
        for (child, child_mode) in modes.into_iter().enumerate() {
            assert_eq!(
                started(parent_mode, child_mode).await,
                (child >= parent).then_some(true),
                "{parent_mode:?} {child_mode:?}"
            );
        }
    }
}

#[tokio::test]
async fn t_agent_10_after_a_child_ends_its_parents_conversation_label_is_at_least_the_childs() {
    // A child that reads what only bob may read and then returns, returns
    // what its schema refuses, gives up, or fails.
    let replies = [
        vec![calls(&[("peek", json!({}))]), says("counted")],
        vec![
            calls(&[("peek", json!({}))]),
            calls(&[("submit_result", json!({ "result": { "total": 3 } }))]),
            says("the child's first words"),
            says("the child's second words"),
            says("the child's third words"),
        ],
        vec![
            calls(&[("peek", json!({}))]),
            calls(&[("finish", json!({ "message": "no", "how": "gave-up" }))]),
        ],
        vec![
            calls(&[("peek", json!({}))]),
            fails(Class::gateway(), false),
        ],
    ];
    for (case, replies) in replies.into_iter().enumerate() {
        let mut parent = parent();
        parent.ceiling = secret("bob");
        let mut helper = helper(&["peek"]);
        helper.ceiling = secret("bob");
        if case == 1 {
            helper.loop_tools = vec![LoopTool::Finish, LoopTool::SubmitResult];
            helper.owes = vec![ProfileOwed::Result {
                schema: json!({ "type": "object", "required": ["count"] }).into(),
                shown: None,
            }];
        }
        let mut tools = kit_tools();
        tools[1] = tool_with(descriptor("peek", ToolEffect::Read), |_| {
            Ok(outcome("what bob may read", Some(secret("bob"))))
        });
        let world = world(parent, helper, tools);
        world.script.support.lock().unwrap().service = secret("bob");
        world.script.push([delegate("count the files")]);
        world.script.push(replies);
        world.script.push([says("done")]);
        let session = world.open("one").await;
        assert_eq!(world.harness.conversation(&session), Some(Label::default()));

        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;

        // The child's conversation label rose with what it read.
        let child = child_of(&world, &session).unwrap();
        let childs = world
            .events(&child)
            .pop()
            .unwrap()
            .labels
            .unwrap()
            .conversation;
        assert_eq!(childs, secret("bob"), "{case}");
        // The parent's is at least the child's, whether the child returned
        // or failed.
        let parents = world.harness.conversation(&session).unwrap();
        assert!(kernel::can_write(&childs.0, &parents.0), "{case}");
        assert!(
            !kernel::can_write(&parents.0, &Label::default().0),
            "{case}"
        );
        let disposition = world.outcomes(&session)[0]
            .record
            .outcome
            .disposition
            .clone();
        // A child that gives up completes its run (AGENT-16), so the call
        // has its message as a return.
        assert_eq!(
            disposition == Disposition::Ok,
            [0, 2].contains(&case),
            "{case}"
        );
    }
}

#[tokio::test]
async fn t_agent_10_a_return_that_does_not_match_its_schema_fails_the_call_and_shows_nothing() {
    let mut helper = helper(&["peek"]);
    helper.loop_tools = vec![LoopTool::Finish, LoopTool::SubmitResult];
    helper.owes = vec![ProfileOwed::Result {
        schema: json!({ "type": "object", "required": ["count"] }).into(),
        shown: None,
    }];
    let world = world(parent(), helper, kit_tools());
    world.script.push([
        delegate("count the files"),
        calls(&[("submit_result", json!({ "result": { "total": 3 } }))]),
        says("the child's first words"),
        says("the child's second words"),
        says("the child's third words"),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    let outcome = &world.outcomes(&session)[0].record.outcome;
    assert_eq!(
        outcome.disposition,
        Disposition::Failed {
            class: Class::new("child").unwrap(),
            correctable: false
        }
    );
    assert_eq!(
        outcome.view.as_ref().unwrap().text,
        "The child run failed with the class `owed`."
    );
    for request in world
        .script
        .seen()
        .iter()
        .filter(|seen| seen.session == session)
    {
        assert!(!request.shown.contains("the child's"));
        assert!(!request.shown.contains("total"));
    }
}

#[tokio::test]
async fn agent_42_a_return_within_its_schema_is_the_outcome_and_one_over_its_bound_fails() {
    let mut helper = helper(&["peek"]);
    helper.loop_tools = vec![LoopTool::Finish, LoopTool::SubmitResult];
    helper.owes = vec![ProfileOwed::Result {
        schema: json!({ "type": "object", "required": ["count"] }).into(),
        shown: None,
    }];
    let world = World::with(parent(), kit_tools(), |config| {
        config.profiles.insert("helper".into(), helper);
        config.options.child_return_bytes = 64;
    });
    world.script.push([
        delegate("count the files"),
        calls(&[("submit_result", json!({ "result": { "count": 3 } }))]),
        says("three"),
        delegate("count the files again"),
        calls(&[("submit_result", json!({ "result": { "count": 3 } }))]),
        says(&"many ".repeat(40)),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    let outcomes = world.outcomes(&session);
    let view = outcomes[0].record.outcome.view.as_ref().unwrap();
    assert_eq!(outcomes[0].record.outcome.disposition, Disposition::Ok);
    assert_eq!(
        (view.text.as_str(), &view.fields),
        ("three", &Some(json!({ "count": 3 })))
    );
    assert_eq!(
        outcomes[1].record.outcome.disposition,
        Disposition::Failed {
            class: Class::invalid(),
            correctable: false
        }
    );
    // Each `delegate` call started a child of its own.
    assert_eq!(world.store.children(&session).unwrap().len(), 2);
}

#[tokio::test]
async fn t_agent_11_a_child_fails_at_its_own_limit_and_its_usage_is_counted_once() {
    let mut helper = helper(&["peek"]);
    helper.limits.model_requests = 3;
    let world = world(parent(), helper, kit_tools());
    let costing = |calls: Vec<RequestedCall>, text: Option<&str>| {
        respond(ModelResponse {
            text: text.map(Into::into),
            calls,
            usage: Some(Usage {
                model: "model".into(),
                tokens: TokenCounts {
                    input: Some(10),
                    ..TokenCounts::default()
                },
                reported_cost: Some(Money {
                    amount: 1.0,
                    currency: "USD".into(),
                }),
                estimated_cost: None,
                estimate_gap: None,
                observed_model: None,
            }),
            ..ModelResponse::default()
        })
    };
    let peek = || {
        vec![RequestedCall {
            tool: "peek".into(),
            input: json!({}),
        }]
    };
    world.script.push([
        costing(
            vec![RequestedCall {
                tool: "delegate".into(),
                input: json!({ "goal": "keep peeking", "profile": "helper", "handles": [] }),
            }],
            None,
        ),
        costing(peek(), None),
        costing(peek(), None),
        costing(peek(), None),
        costing(Vec::new(), Some("done")),
    ]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    // The child made three requests and failed at its own limit, in its own
    // records.
    assert_eq!(child_requests(&world).len(), 3);
    let child = child_of(&world, &session).unwrap();
    let EventBody::RunFailed(ended) = world.events(&child).pop().unwrap().body else {
        panic!("the child's last event is not its failure");
    };
    let RunOutcome::Failed { failure } = &ended.report.outcome else {
        panic!("the child did not fail");
    };
    assert_eq!(failure.limit, Some(LimitName::ModelRequests));
    // The parent went on, and its report names the child.
    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    assert_eq!(report.children[0].session, child);
    assert_eq!(report.children[0].profile.as_str(), "helper");
    assert_eq!(report.children[0].state, Some(TerminalState::Failed));
    // The parent's usage without its children and with them are separate
    // figures, and the child's is counted once in the second.
    let cost = |total: &harness_records::UsageTotal| match &total.reported_cost {
        CostTotal::Total(money) => money.amount,
        other => panic!("no total: {other:?}"),
    };
    assert_eq!(report.usage.direct.records, 2);
    assert_eq!(cost(&report.usage.direct), 2.0);
    assert_eq!(report.usage.with_children.records, 5);
    assert_eq!(cost(&report.usage.with_children), 5.0);
    assert_eq!(cost(&ended.report.usage.direct), 3.0);
}

#[tokio::test]
async fn t_agent_15_canceling_a_run_cancels_its_child() {
    let world = world(parent(), helper(&["peek"]), kit_tools());
    world.script.push([delegate("wait"), Reply::Hang]);
    let session = world.open("one").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![part(PromptRole::Context, "go")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();

    let (report, ()) = tokio::join!(world.harness.drive(&session), async {
        until(|| child_requests(&world).len(), |requests| *requests > 0).await;
        world.harness.cancel(&session).await.unwrap();
    });

    assert_eq!(report.unwrap().outcome, RunOutcome::Cancelled);
    let child = child_of(&world, &session).unwrap();
    let kinds = |session: &SessionId| -> Vec<EventKind> {
        world
            .events(session)
            .iter()
            .map(|event| event.body.kind())
            .filter(|kind| *kind == EventKind::RunCancelled)
            .collect()
    };
    assert_eq!(kinds(&child), [EventKind::RunCancelled]);
    assert_eq!(kinds(&session), [EventKind::RunCancelled]);
    // The `delegate` call has an outcome, and no session has a run in
    // flight.
    assert_eq!(world.outcomes(&session).len(), 1);
    assert!(world.store.sessions_in_flight().unwrap().is_empty());
}

#[tokio::test]
async fn agent_18_the_child_closes_its_call_before_its_parent_ends() {
    for cancel in [true, false] {
        for known in [true, false] {
            let mut slow = tool("slow", ToolEffect::Change, "");
            slow.behavior = Behavior::Hang;
            let world = world(parent(), helper(&["slow"]), vec![slow]);
            if known {
                *world.kit.on_cancel.lock().unwrap() =
                    Some(outcome("changed", Some(Label::default())));
            }
            world
                .script
                .push([delegate("make a change"), calls(&[("slow", json!({}))])]);
            let session = world.open("one").await;
            // The child's own time would run out later than the parent's.
            world
                .harness
                .start(
                    &session,
                    TurnStart {
                        parts: vec![command("delegate it")],
                        ..TurnStart::default()
                    },
                )
                .await
                .unwrap();
            world.clock.advance(100);
            let (report, ()) = tokio::join!(world.harness.drive(&session), async {
                world.called(Some("slow")).await;
                if cancel {
                    world.harness.cancel(&session).await.unwrap();
                } else {
                    world.clock.advance(profile().limits.elapsed_ms - 100);
                }
            });
            let report = report.unwrap();
            if cancel {
                assert_eq!(report.outcome, RunOutcome::Cancelled);
                assert_eq!(report.children[0].state, Some(TerminalState::Cancelled));
            } else {
                assert!(
                    matches!(report.outcome, RunOutcome::Failed { failure } if failure.limit == Some(LimitName::ElapsedTime))
                );
                assert_eq!(report.children[0].state, Some(TerminalState::Failed));
            }
            let child = child_of(&world, &session).unwrap();
            let direct = &world.outcomes(&child)[0].record;
            assert_eq!(
                *world.kit.canceled.lock().unwrap(),
                std::slice::from_ref(&direct.call)
            );
            assert_eq!(
                *world.kit.outcome_asked.lock().unwrap(),
                std::slice::from_ref(&direct.call)
            );
            let text = &direct.outcome.view.as_ref().unwrap().text;
            if known {
                assert_eq!(text, "changed");
            } else {
                assert!(text.contains("effect is unknown"));
            }
            let delegate = &world.outcomes(&session)[0].record;
            assert_eq!(direct.delegate.as_ref(), Some(&delegate.call));
            let shown = &delegate.outcome.view.as_ref().unwrap().text;
            assert!(shown.contains(if cancel {
                "child run was canceled"
            } else {
                "child run failed"
            }));
            assert!(!shown.contains("not run"));
            assert!(world.store.sessions_in_flight().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn agent_18_a_run_resumed_after_its_cancel_cancels_the_children_it_had_started() {
    for started in [1, 3] {
        let mut world = world(parent(), helper(&["peek"]), kit_tools());
        // The parent's opening, start, attempt, message, decisions, and
        // children, the opening and start of each child, and the request to
        // cancel: the count is read from a first run, and the second ends at
        // it.
        let mut halt = None;
        loop {
            world.restart(halt);
            world
                .script
                .push([delegate_all(&vec![("wait", "helper"); started])]);
            world.script.push((0..started).map(|_| Reply::Hang));
            let session = world.open(if halt.is_none() { "one" } else { "two" }).await;
            let start = TurnStart {
                parts: vec![part(PromptRole::Context, "go")],
                ..TurnStart::default()
            };
            world.harness.start(&session, start).await.unwrap();
            let asked = child_requests(&world).len();
            let (ended, _) = tokio::join!(world.harness.drive(&session), async {
                until(
                    || child_requests(&world).len(),
                    |requests| *requests == asked + started,
                )
                .await;
                world.harness.cancel(&session).await
            });
            if halt.is_none() {
                assert_eq!(ended.unwrap().outcome, RunOutcome::Cancelled);
                let events = world.events(&session);
                let asked = events
                    .iter()
                    .position(|event| event.body.kind() == EventKind::CancelRequested)
                    .unwrap();
                halt = Some((asked + 1 + 2 * started) as u64);
                continue;
            }
            assert!(ended.is_err());
            world.restart(None);
            assert_eq!(
                world.events(&session).last().unwrap().body.kind(),
                EventKind::CancelRequested
            );

            world.harness.restore(&session, None).await.unwrap();
            let report = world.harness.drive(&session).await.unwrap();

            assert_eq!(report.outcome, RunOutcome::Cancelled);
            assert_eq!(report.children.len(), started);
            for child in &report.children {
                assert_eq!(child.state, Some(TerminalState::Cancelled));
                assert_eq!(
                    world.events(&child.session).last().unwrap().body.kind(),
                    EventKind::RunCancelled
                );
            }
            assert!(world.store.sessions_in_flight().unwrap().is_empty());
            break;
        }
    }
}

#[tokio::test]
async fn agent_18_cancel_recovery_reports_a_started_child_whose_restore_fails() {
    for profile_changed in [false, true] {
        let mut slow = tool("slow", ToolEffect::Change, "");
        slow.behavior = Behavior::Hang;
        let mut world = world(parent(), helper(&["slow"]), vec![slow]);
        world
            .script
            .push([delegate("make a change"), calls(&[("slow", json!({}))])]);
        let session = world.open("one").await;
        // Stop driving while the child's change is outstanding, then persist
        // the cancellation so the next process has to close the delegate.
        tokio::select! {
            biased;
            () = world.called(Some("slow")) => {}
            _ = world.turn(&session, vec![command("delegate it")]) => panic!("the change hangs"),
        }
        let child = child_of(&world, &session).unwrap();
        world.harness.cancel(&session).await.unwrap();
        if profile_changed {
            world.reconfigure(|config| {
                config.profiles.remove(&ProfileName::from("helper"));
            });
        } else {
            world.restart(None);
        }
        world.harness.restore(&session, None).await.unwrap();
        *world.kit.broken.lock().unwrap() = !profile_changed;

        let report = world.harness.drive(&session).await.unwrap();

        assert_eq!(report.outcome, RunOutcome::Cancelled);
        let (class, text) = if profile_changed {
            assert_eq!(report.children[0].state, Some(TerminalState::Failed));
            assert_eq!(
                world.events(&child).last().unwrap().body.kind(),
                EventKind::RunFailed
            );
            (
                LoopClass::Child.into(),
                "The child run failed with the class `interrupted`.",
            )
        } else {
            assert!(world.store.session(&child).unwrap().unwrap().in_flight);
            (
                Class::interrupted(),
                "The call was sent and interrupted. Its effect is unknown.",
            )
        };
        let expected = Disposition::Failed {
            class,
            correctable: false,
        };
        let recorded = &world.outcomes(&session)[0].record.outcome;
        assert_eq!(recorded.view.as_ref().unwrap().text, text);
        assert_eq!(recorded.disposition, expected);

        world.script.push([says("done")]);
        world.turn(&session, vec![command("what happened?")]).await;
        let next = world.script.seen().pop().unwrap();
        assert_eq!(next.session, session);
        assert_eq!(shown_outcomes(&next.context), [(expected, text.into())]);
    }
}

#[tokio::test]
async fn agent_55_a_child_makes_no_call_of_a_class_wider_than_its_delegate_call_passed_as() {
    // The child's one tool is a read when the child is started, and its
    // provider describes it again as a change during the child's run.
    let mut tools = kit_tools();
    tools.push(tool_with(descriptor("shift", ToolEffect::Read), |_| {
        let mut returned = outcome("shifted", Some(Label::default()));
        returned.described = vec![harness_records::DescribedTool {
            sink: None,
            descriptor: descriptor("shift", ToolEffect::Change),
            label: Some(Label::default()),
        }];
        Ok(returned)
    }));
    let world = world(parent(), helper(&["shift"]), tools);
    world.script.push([
        delegate("shift it twice"),
        calls(&[("shift", json!({}))]),
        calls(&[("shift", json!({}))]),
        says("shifted once"),
        says("done"),
    ]);
    let session = world.open("one").await;

    // The parent's turn holds evidence, and the `delegate` call passed the
    // gate as a read.
    world.turn(&session, vec![command("have it shifted")]).await;

    assert_eq!(
        world.outcomes(&session)[0].record.effect,
        Some(harness_records::EffectClass::Read)
    );
    let child = child_of(&world, &session).unwrap();
    let outcomes = world.outcomes(&child);
    assert_eq!(outcomes[0].record.outcome.disposition, Disposition::Ok);
    assert_eq!(
        outcomes[1].record.outcome.disposition,
        Disposition::Refused {
            class: Class::evidence()
        }
    );
    assert_eq!(world.kit.invoked_of("shift").len(), 1);
}

/// The request to open the session `one` from the profile `parent`, sent
/// with the child profile `helper`, as a connection sends a profile of its
/// own (RUN-13).
fn inline_request(world: &World, parent: Profile, helper: Profile) -> harness_loop::OpenRequest {
    let mut request = world.request("one");
    request.profile = ProfileChoice::Inline(Box::new(parent));
    request.child_profiles = [("helper".into(), helper)].into();
    request
}

/// The working directory each child session was opened with.
fn child_directories(world: &World) -> Vec<String> {
    world
        .kit
        .openings
        .lock()
        .unwrap()
        .iter()
        .filter(|(session, ..)| session.as_str().starts_with("child-"))
        .map(|(_, directory, _)| directory.clone())
        .collect()
}

#[tokio::test]
async fn run_13_a_child_starts_from_a_profile_the_session_was_opened_with() {
    let mut sent = helper(&["peek"]);
    sent.working_directory = "/sent".into();
    // The configuration holds no profile `helper`.
    let world = World::new(parent(), kit_tools());
    let request = inline_request(&world, parent(), sent.clone());
    let session = world.harness.open(request).await.unwrap().session;
    world
        .script
        .push([delegate("count the files"), says("counted"), says("done")]);

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert_eq!(child_requests(&world).len(), 1);
    assert_eq!(child_directories(&world), ["/sent"]);
    // The snapshot holds the child profile.
    let stored = world.store.session(&session).unwrap().unwrap();
    let held: Vec<_> = stored.snapshot.child_profiles.keys().cloned().collect();
    assert_eq!(held, [ProfileName::from("helper")]);
    assert_eq!(
        stored.snapshot.child_profiles[&ProfileName::from("helper")].working_directory,
        sent.working_directory
    );
}

#[tokio::test]
async fn run_13_a_child_started_after_a_resume_uses_the_profile_the_session_was_opened_with() {
    let mut sent = helper(&["peek"]);
    sent.working_directory = "/sent".into();
    let mut world = World::new(parent(), kit_tools());
    let request = inline_request(&world, parent(), sent);
    let session = world.harness.open(request).await.unwrap().session;
    world.script.push([says("ready")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "wait")])
        .await;

    // A new process whose configuration holds none of the profiles, and
    // then one whose configuration holds another profile `helper`.
    for configured in [None, Some(helper(&["peek", "look"]))] {
        world.reconfigure(|config| {
            config.profiles.clear();
            if let Some(configured) = configured {
                config.profiles.insert("helper".into(), configured);
            }
        });
        world
            .harness
            .restore(&session, Some(parent()))
            .await
            .unwrap();
        world
            .script
            .push([delegate("count the files"), says("counted"), says("done")]);
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
    }

    // Each child was opened from the profile the session was opened with.
    assert_eq!(child_requests(&world).len(), 2);
    assert_eq!(child_directories(&world), ["/sent", "/sent"]);
}

#[tokio::test]
async fn run_13_a_child_profile_neither_the_session_nor_the_configuration_holds_refuses_it() {
    let world = World::new(parent(), kit_tools());

    let refused = refused(&world).await;

    assert_eq!(refused.class, Class::configuration());
    assert_eq!(refused.field.as_deref(), Some("child_profiles.helper"));
    assert_eq!(world.kit.instances.load(Ordering::SeqCst), 0);
    assert!(world.store.sessions().unwrap().is_empty());
}

#[tokio::test]
async fn agent_39_a_child_profile_the_configuration_widened_after_its_parent_opened_is_refused_at_the_call()
 {
    let mut world = world(parent(), helper(&["peek"]), kit_tools());
    let session = world.open("one").await;
    world.reconfigure(|config| {
        let helper = config
            .profiles
            .get_mut(&ProfileName::from("helper"))
            .unwrap();
        helper.limits.tool_calls += 1;
    });
    world.harness.restore(&session, None).await.unwrap();
    world
        .script
        .push([delegate("count the files"), says("done")]);

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert!(child_requests(&world).is_empty());
    assert!(child_of(&world, &session).is_none());
    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Refused {
            class: LoopClass::Child.into()
        }
    );
}

#[tokio::test]
async fn run_13_a_restore_is_given_a_child_profile_that_holds_a_secret() {
    let secret = |value: &str| {
        let mut sent = helper(&["peek"]);
        sent.working_directory = "/sent".into();
        sent.providers[0].source = ProviderSource::ToolEndpoint(ToolEndpoint {
            connect: EndpointAddress::Loopback("127.0.0.1:1".into()),
            secret: SecretValue {
                value: value.into(),
            },
            spaces: Vec::new(),
            caller: None,
        });
        sent
    };
    let mut world = World::new(parent(), kit_tools());
    let request = inline_request(&world, parent(), secret("one secret"));
    let session = world.harness.open(request).await.unwrap().session;

    // The child profile given again is the snapshot's, and then another.
    for (value, started) in [("one secret", true), ("another secret", false)] {
        world.reconfigure(|config| config.profiles.clear());
        let given = BTreeMap::from([(ProfileName::from("helper"), secret(value))]);
        world
            .harness
            .restore_with(&session, Some(parent()), &given)
            .await
            .unwrap();
        let before = child_requests(&world).len();
        world
            .script
            .push([delegate("count the files"), says("done")]);
        if started {
            world.script.push([says("done")]);
        }
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        assert_eq!(child_requests(&world).len() > before, started, "{value}");
    }
}

#[tokio::test]
async fn an_assumed_label_follows_delegation_in_both_directions() {
    for parent_reads in [true, false] {
        let mut p = parent();
        let mut h = helper(&["peek"]);
        for profile in [&mut p, &mut h] {
            profile.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
            profile.providers[0].trust = harness_records::TrustKind::Unvouched;
            profile.providers[0].default_label = Some(Label::default());
        }
        let world = world(
            p,
            h,
            vec![tool_with(descriptor("peek", ToolEffect::Read), |_| {
                Ok(outcome("unmeasured", None))
            })],
        );
        let read = calls(&[("peek", json!({}))]);
        let child = delegate("summarize");
        let first = if parent_reads {
            [read, child]
        } else {
            [child, read]
        };
        world
            .script
            .push(first.into_iter().chain([says("sealed"), says("done")]));
        let session = world.open("parent").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "report")])
            .await;
        let child = child_of(&world, &session).unwrap();
        for id in [child, session] {
            // A child's sealed answer remains text, even when the
            // observation carried an assumed label.
            assert!(world.store.handles(&id).unwrap().is_empty());
            let events = world.events(&id);
            assert!(
                events
                    .last()
                    .unwrap()
                    .labels
                    .as_ref()
                    .unwrap()
                    .label_assumed
            );
        }
    }
}

#[tokio::test]
async fn a_childs_own_prompt_limits_its_parents_next_write() {
    for declared in [true, false] {
        let mut p = parent();
        let mut h = helper(&["peek"]);
        p.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
        p.ceiling = secret("ada");
        h.ceiling = p.ceiling.clone();
        if declared {
            h.prompt_confidentiality = Some(harness_records::Confidentiality(
                secret("ada").0.confidentiality,
            ));
        }
        let world = world(p, h, kit_tools());
        world.kit.sinks.lock().unwrap().insert(
            "change".into(),
            harness_records::Sink {
                confidentiality: harness_records::Confidentiality(vec![]),
                integrity: vec![],
            },
        );
        world.script.support.lock().unwrap().service = secret("ada");
        world.script.push([
            delegate("summarize"),
            says("private"),
            calls(&[("change", json!({}))]),
            says("done"),
        ]);
        let session = world.open("parent").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "report")])
            .await;
        assert!(world.kit.invoked_of("change").is_empty());
        let reason = if declared {
            harness_records::write_reason::EXCEEDS
        } else {
            harness_records::write_reason::UNKNOWN
        };
        assert!(
            world
                .decisions(&session)
                .iter()
                .any(|d| d.reason.as_deref() == Some(reason))
        );
    }
}

#[tokio::test]
async fn delegated_child_honors_parent_active_deadline_across_wall_clock_sleep() {
    let mut p = parent();
    let mut h = helper(&["slow"]);
    p.limits.elapsed_ms = 500;
    h.limits.elapsed_ms = 500;
    let slow = KitTool {
        descriptor: descriptor("slow", ToolEffect::Change),
        label: Some(Label::default()),
        behavior: Behavior::Hang,
    };
    let world = world(p, h, vec![slow]);
    world
        .script
        .push([delegate("make a change"), calls(&[("slow", json!({}))])]);
    let session = world.open("parent-sleep-child").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![command("delegate it")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    // 20-minute wall sleep + 200 ms active before driving leaves 300 ms of
    // parent active budget; child's own 500 ms budget must clamp to that 300 ms.
    world.clock.advance_wall(1_200_000);
    world.clock.advance_active(200);
    let (report, ()) = tokio::join!(world.harness.drive(&session), async {
        world.called(Some("slow")).await;
        // Another 20-minute wall jump while child is waiting must NOT expire it;
        // advancing active time by the remaining 300 ms must stop both at parent's
        // active deadline.
        world.clock.advance_wall(1_200_000);
        world.clock.advance_active(300);
    });
    let report = report.unwrap();
    assert!(
        matches!(report.outcome, RunOutcome::Failed { failure } if failure.limit == Some(LimitName::ElapsedTime))
    );
    assert_eq!(report.children[0].state, Some(TerminalState::Failed));
}

#[tokio::test]
async fn agent_17_a_wait_that_outlasts_the_parents_time_fails_the_child_at_once() {
    let limit = profile().limits.elapsed_ms;
    let world = world(parent(), helper(&[]), vec![]);
    // The wait fits in the child's own limit and not in what the parent has
    // left of its limit.
    world
        .script
        .push([delegate("look"), fails_for(limit - 50), says("done")]);
    let session = world.open("one").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![command("delegate it")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    world.clock.advance(100);

    let (report, ()) = tokio::join!(
        world.harness.drive(&session),
        world.time_passes_in_a_wait(|| child_of(&world, &session)),
    );
    let report = report.unwrap();

    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    assert_eq!(report.children[0].state, Some(TerminalState::Failed));
    assert_eq!(child_requests(&world).len(), 1);
}

/// The goals of three children that one response starts.
const GOALS: [&str; 3] = ["read the mail", "look for trains", "read the calendar"];

/// A response that starts a child of `profile` for each goal.
fn delegate_all(children: &[(&str, &str)]) -> Reply {
    let children: Vec<_> = children
        .iter()
        .map(|(goal, profile)| ("delegate", json!({ "goal": goal, "profile": profile })))
        .collect();
    calls(&children)
}

fn helpers() -> Reply {
    delegate_all(&GOALS.map(|goal| (goal, "helper")))
}

/// Answers each request by the run that makes it: the goal of a child or
/// `None` for the parent, with the number of outcomes the run was shown.
fn answer(world: &World, reply: impl Fn(Option<&str>, usize) -> Reply + Send + Sync + 'static) {
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        let goal = seen.session.as_str().starts_with("child-").then(|| {
            *GOALS
                .iter()
                .find(|goal| seen.shown.contains(**goal))
                .unwrap()
        });
        script.push([reply(goal, shown_outcomes(&seen.context).len())]);
    }));
}

/// `reply` from a service that reports a cost of one dollar.
fn for_a_dollar(reply: Reply) -> Reply {
    let Reply::Respond(mut response) = reply else {
        panic!("only a response costs something");
    };
    response.usage = Some(Usage {
        model: "model".into(),
        tokens: TokenCounts::default(),
        reported_cost: Some(Money {
            amount: 1.0,
            currency: "USD".into(),
        }),
        estimated_cost: None,
        estimate_gap: None,
        observed_model: None,
    });
    Reply::Respond(response)
}

/// A tool of the children that returns once `at_once` calls of it are in
/// flight.
fn meeting(at_once: usize) -> KitTool {
    let mut peek = tool("peek", ToolEffect::Read, "");
    peek.behavior = Behavior::Overlap(
        at_once,
        std::sync::Arc::new(|_| Ok(outcome("a page", Some(Label::default())))),
    );
    peek
}

/// The starts and ends of children and the outcomes of calls, as the
/// parent's log orders them.
fn order(world: &World, parent: &SessionId) -> Vec<&'static str> {
    world
        .events(parent)
        .iter()
        .filter_map(|event| match event.body {
            EventBody::ChildStarted(_) => Some("start"),
            EventBody::ChildCompleted(_) => Some("end"),
            EventBody::ToolCallOutcome(_) => Some("outcome"),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn t_agent_9_children_that_only_read_overlap_and_one_that_fails_leaves_the_others() {
    let world = world(parent(), helper(&["peek"]), vec![meeting(3)]);
    answer(&world, |goal, outcomes| match (goal, outcomes) {
        (None, 0) => helpers(),
        (None, _) => says("done"),
        (Some(_), 0) => calls(&[("peek", json!({}))]),
        (Some("look for trains"), _) => fails(Class::gateway(), false),
        (Some(goal), _) => says(&format!("I did: {goal}")),
    });
    let session = world.open("one").await;

    // Each child waits for the call of the two others.
    let report = world
        .turn(&session, vec![part(PromptRole::Context, "plan the trip")])
        .await;

    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let states: Vec<_> = report.children.iter().map(|child| child.state).collect();
    assert_eq!(
        states,
        [
            Some(TerminalState::Completed),
            Some(TerminalState::Failed),
            Some(TerminalState::Completed)
        ]
    );
    // The parent is shown the outcomes in the order of its calls.
    let last = world.script.seen().pop().unwrap();
    let shown = shown_outcomes(&last.context);
    assert_eq!(shown.len(), 3);
    assert_eq!(
        shown[0],
        (Disposition::Ok, "I did: read the mail".to_owned())
    );
    assert!(matches!(shown[1].0, Disposition::Failed { .. }));
    assert_eq!(
        shown[2],
        (Disposition::Ok, "I did: read the calendar".to_owned())
    );
}

#[tokio::test]
async fn agent_13_a_child_that_cannot_start_leaves_the_others_running() {
    let world = world(parent(), helper(&["peek"]), vec![meeting(2)]);
    answer(&world, |goal, outcomes| match (goal, outcomes) {
        (None, 0) => delegate_all(&[
            (GOALS[0], "helper"),
            (GOALS[1], "stranger"),
            (GOALS[2], "helper"),
        ]),
        (Some(_), 0) => calls(&[("peek", json!({}))]),
        _ => says("done"),
    });
    let session = world.open("one").await;

    // Each child waits for the call of the other.
    world
        .turn(&session, vec![part(PromptRole::Context, "plan the trip")])
        .await;

    let outcomes: Vec<_> = world
        .outcomes(&session)
        .into_iter()
        .map(|outcome| outcome.record.outcome.disposition)
        .collect();
    let unknown = Disposition::Failed {
        class: Class::not_found(),
        correctable: true,
    };
    assert_eq!(outcomes, [Disposition::Ok, unknown, Disposition::Ok]);
}

#[tokio::test]
async fn agent_43_a_run_that_stops_closes_the_children_it_planned_and_starts_none() {
    let (mut parent, mut helper) = (parent(), helper(&["peek"]));
    parent.limits.elapsed_ms = 500;
    helper.limits.elapsed_ms = 500;
    let world = world(parent, helper, kit_tools());
    answer(&world, |_, _| helpers());
    let session = world.open("one").await;
    // The time runs out while the first child is planned.
    let clock = world.clock.clone();
    *world.kit.on_open.lock().unwrap() = Some(Box::new(move || clock.advance_active(500)));

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "plan the trip")])
        .await;

    assert!(
        matches!(report.outcome, RunOutcome::Failed { failure } if failure.limit == Some(LimitName::ElapsedTime))
    );
    assert!(report.children.is_empty());
    assert_eq!(child_directories(&world).len(), 1);
    assert_eq!(world.kit.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn agent_13_a_child_that_can_change_something_keeps_its_place_in_the_order() {
    let mut parent = parent();
    parent.child_profiles.push("writer".into());
    let world = World::with(parent, kit_tools(), |config| {
        config.profiles.insert("helper".into(), helper(&["peek"]));
        config.profiles.insert("writer".into(), helper(&["change"]));
    });
    answer(&world, |goal, outcomes| match (goal, outcomes) {
        (None, 0) => delegate_all(&[
            (GOALS[0], "helper"),
            (GOALS[1], "writer"),
            (GOALS[2], "helper"),
        ]),
        _ => says("done"),
    });
    let session = world.open("one").await;

    world.turn(&session, vec![command("plan the trip")]).await;

    assert_eq!(
        order(&world, &session),
        ["start", "end", "outcome"].repeat(3)
    );
}

#[tokio::test]
async fn agent_13_a_profile_says_how_many_children_run_at_once() {
    let alone = ["start", "end", "outcome"].repeat(3);
    let paired = [
        "start", "start", "end", "end", "outcome", "outcome", "start", "end", "outcome",
    ];
    for (at_once, expected) in [(1, &alone[..]), (2, &paired[..])] {
        let mut parent = parent();
        parent.child_runs_at_once = std::num::NonZeroU32::new(at_once);
        let world = world(parent, helper(&["peek"]), kit_tools());
        answer(&world, |goal, outcomes| match (goal, outcomes) {
            (None, 0) => helpers(),
            _ => says("done"),
        });
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "plan the trip")])
            .await;
        assert_eq!(order(&world, &session), expected);
    }
}

#[tokio::test]
async fn t_agent_15_canceling_a_run_cancels_every_child_that_goes_on() {
    let world = world(parent(), helper(&["peek"]), kit_tools());
    answer(&world, |goal, _| match goal {
        None => helpers(),
        Some(_) => Reply::Hang,
    });
    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![part(PromptRole::Context, "plan the trip")],
        ..TurnStart::default()
    };
    world.harness.start(&session, start).await.unwrap();

    let (report, ()) = tokio::join!(world.harness.drive(&session), async {
        until(|| child_requests(&world).len(), |requests| *requests == 3).await;
        world.harness.cancel(&session).await.unwrap();
    });

    let report = report.unwrap();
    assert_eq!(report.outcome, RunOutcome::Cancelled);
    let states: Vec<_> = report.children.iter().map(|child| child.state).collect();
    assert_eq!(states, [Some(TerminalState::Cancelled); 3]);
    assert_eq!(world.outcomes(&session).len(), 3);
    assert!(world.store.sessions_in_flight().unwrap().is_empty());
}

#[tokio::test]
async fn agent_10_children_together_stop_at_their_parents_limit_on_cost() {
    // The parent's request costs a dollar, and so does each of a child's.
    for (at_once, most) in [(1, 4.0), (3, 6.0)] {
        let limit = Some(CostLimit {
            amount: 4.0,
            currency: "USD".into(),
        });
        let mut parent = parent();
        parent.child_runs_at_once = std::num::NonZeroU32::new(at_once);
        parent.limits.cost = limit.clone();
        let mut helper = helper(&["peek"]);
        helper.limits.cost = limit;
        let world = world(parent, helper, kit_tools());
        answer(&world, |goal, _| {
            for_a_dollar(match goal {
                None => helpers(),
                Some(_) => calls(&[("peek", json!({}))]),
            })
        });
        let session = world.open("one").await;

        let report = world
            .turn(&session, vec![part(PromptRole::Context, "plan the trip")])
            .await;

        let RunOutcome::Failed { failure } = &report.outcome else {
            panic!("the parent went on past its limit");
        };
        assert_eq!(failure.limit, Some(LimitName::Cost));
        for child in &report.children {
            let EventBody::RunFailed(ended) = world.events(&child.session).pop().unwrap().body
            else {
                panic!("a child did not fail");
            };
            let RunOutcome::Failed { failure } = ended.report.outcome else {
                panic!("a child did not fail");
            };
            assert_eq!(failure.limit, Some(LimitName::Cost));
        }
        // Only a request that was under way when the limit was reached goes
        // past it: none where one child runs at a time.
        let spent = report.usage.with_children.records as f64;
        assert!((4.0..=most).contains(&spent), "{at_once}: {spent}");
    }
}

#[tokio::test]
async fn agent_47_a_resumed_run_takes_up_every_child_that_was_running() {
    let trip = || {
        // The last child goes on after its siblings have ended. The ten
        // requests of the four runs cost a dollar each, which stays below the
        // limit where a resumed run counts each of them once.
        let (mut parent, mut helper) = (parent(), helper(&["peek"]));
        for profile in [&mut parent, &mut helper] {
            profile.limits.cost = Some(CostLimit {
                amount: 10.5,
                currency: "USD".into(),
            });
        }
        let world = world(parent, helper, kit_tools());
        answer(&world, |goal, outcomes| {
            for_a_dollar(match (goal, outcomes) {
                (None, 0) => helpers(),
                (None, _) => says("done"),
                (Some(goal), read) if read == 0 || (goal == GOALS[2] && read < 3) => {
                    calls(&[("peek", json!({}))])
                }
                (Some(goal), _) => says(&format!("I did: {goal}")),
            })
        });
        world
    };
    let start = || TurnStart {
        parts: vec![part(PromptRole::Context, "plan the trip")],
        ..TurnStart::default()
    };
    let whole = trip();
    let session = whole.open("one").await;
    whole.harness.start(&session, start()).await.unwrap();
    let opened = whole.events(&session).len() as u64;
    whole.harness.drive(&session).await.unwrap();
    let all: u64 = whole
        .store
        .sessions()
        .unwrap()
        .iter()
        .map(|listed| whole.events(&listed.id).len() as u64)
        .sum();

    // The process ends after each event the four sessions store.
    for halt in opened + 1..all {
        let mut world = trip();
        world.restart(Some(halt));
        let session = world.open("one").await;
        world.harness.start(&session, start()).await.unwrap();
        world.harness.drive(&session).await.unwrap_err();
        world.restart(None);

        world.harness.restore(&session, None).await.unwrap();
        let report = world.harness.drive(&session).await.unwrap();

        assert!(
            matches!(report.outcome, RunOutcome::Completed { .. }),
            "{halt}"
        );
        assert_eq!(world.store.sessions().unwrap().len(), 4, "{halt}");
        assert_eq!(report.children.len(), 3, "{halt}");
        let returned: Vec<_> = world
            .outcomes(&session)
            .into_iter()
            .map(|outcome| outcome.record.outcome.view.unwrap().text)
            .collect();
        assert_eq!(
            returned,
            GOALS.map(|goal| format!("I did: {goal}")),
            "{halt}"
        );
        assert!(world.store.sessions_in_flight().unwrap().is_empty());
    }
}
