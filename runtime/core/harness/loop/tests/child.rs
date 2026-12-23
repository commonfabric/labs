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
use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::Ordering},
};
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
                schema: json!({ "type": "object", "required": ["count"] }),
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
        schema: json!({ "type": "object", "required": ["count"] }),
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
        schema: json!({ "type": "object", "required": ["count"] }),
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
async fn agent_18_a_run_resumed_after_its_cancel_cancels_the_child_it_had_started() {
    let mut world = world(parent(), helper(&["peek"]), kit_tools());
    // The parent's opening, start, attempt, message, decisions, and child,
    // the child's opening and start, and the request to cancel: the count
    // is read from a first run, and the second ends at it.
    let mut halt = None;
    loop {
        world.restart(halt);
        world.script.push([delegate("wait"), Reply::Hang]);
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
                |requests| *requests > asked,
            )
            .await;
            world.harness.cancel(&session).await
        });
        let child = child_of(&world, &session).unwrap();
        if halt.is_none() {
            assert_eq!(ended.unwrap().outcome, RunOutcome::Cancelled);
            let events = world.events(&session);
            let asked = events
                .iter()
                .position(|event| event.body.kind() == EventKind::CancelRequested)
                .unwrap();
            halt = Some((asked + 1 + 2) as u64);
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
        assert_eq!(report.children.len(), 1);
        assert_eq!(report.children[0].state, Some(TerminalState::Cancelled));
        assert_eq!(
            world.events(&child).last().unwrap().body.kind(),
            EventKind::RunCancelled
        );
        assert!(world.store.sessions_in_flight().unwrap().is_empty());
        break;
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

fn atom(class: &str) -> kernel::Atom {
    kernel::Atom::Resource {
        class: class.into(),
        subject: "did:key:ada".into(),
        scope: [("site".to_string(), "https://shop.example".to_string())].into(),
    }
}

fn label_of(atom: kernel::Atom) -> Label {
    Label(kernel::Label {
        confidentiality: vec![vec![atom]],
        integrity: vec![],
    })
}

/// A parent whose tool `ask` asks the loop for one `helper` child with the
/// prompt `text` labeled `stated`, and returns the child's answer.
fn consulting(text: &str, stated: Label, ceiling: Vec<kernel::Atom>) -> (Profile, KitTool) {
    consulting_for(text, stated, ceiling, None)
}

/// As [`consulting`], with the request saying why the child may read
/// beyond the parent's ceiling.
fn consulting_for(
    text: &str,
    stated: Label,
    ceiling: Vec<kernel::Atom>,
    exceeding: Option<harness_records::Exceeding>,
) -> (Profile, KitTool) {
    let mut parent = profile();
    parent.child_profiles = vec!["helper".into()];
    let text = text.to_owned();
    let asks: Asks = Arc::new(move |_| {
        vec![harness_loop::ChildRequest {
            profile: "helper".into(),
            parts: vec![(text.clone(), stated.clone())],
            references: Vec::new(),
            referents: Vec::new(),
            schema: Some(json!({
                "type": "object",
                "properties": { "red": { "type": "boolean" } },
                "required": ["red"],
                "additionalProperties": false,
            })),
            ceiling: ceiling.clone(),
            exceeding: exceeding.clone(),
        }]
    });
    let answers: Answers = Arc::new(|returns| {
        let text = match &returns[0] {
            harness_loop::ChildReturn {
                result: Some(result),
                ..
            } => format!("answered {result}"),
            harness_loop::ChildReturn { failed, .. } => format!("failed {failed:?}"),
        };
        outcome(&text, Some(Label::default()))
    });
    let tool = KitTool {
        descriptor: descriptor("ask", ToolEffect::Read),
        label: Some(Label::default()),
        behavior: Behavior::Consult(asks, answers),
    };
    (parent, tool)
}

fn submitting() -> Profile {
    let mut helper = helper(&[]);
    helper.loop_tools = vec![LoopTool::SubmitResult];
    helper
}

#[tokio::test]
async fn t_agent_57_a_provider_starts_a_child_with_its_own_prompt_and_reads_its_typed_return() {
    let (parent, ask) = consulting("Is the box red?", Label::default(), Vec::new());
    let world = world(parent, submitting(), vec![ask]);
    world.script.push([
        calls(&[("ask", json!({}))]),
        calls(&[("submit_result", json!({ "result": { "red": true } }))]),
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
    assert_eq!(child.len(), 1);
    assert_eq!(child[0].context.len(), 1);
    assert!(matches!(
        &child[0].context[0],
        ContextItem::Prompt { role: PromptRole::Context, text, .. } if text == "Is the box red?"
    ));
    assert!(!child[0].shown.contains("the parent's own plan"));
    let seen = world.script.seen();
    let last = seen.last().unwrap();
    assert_eq!(
        shown_outcomes(&last.context)[0],
        (Disposition::Ok, "answered {\"red\":true}".to_owned())
    );
}

#[tokio::test]
async fn t_agent_43_each_child_of_a_call_is_recorded_with_what_its_parent_listed() {
    // The provider lists an atom, and asks for two children in one call.
    let (parent, mut ask) = consulting("Is the box red?", Label::default(), Vec::new());
    let Behavior::Consult(asks, answers) = ask.behavior else {
        panic!("a consulting tool")
    };
    let twice: Asks = Arc::new(move |call| [asks(call), asks(call)].concat());
    ask.behavior = Behavior::Consult(twice, answers);
    let world = world(parent, submitting(), vec![ask]);
    let listed = vec![harness_records::Listed(atom("web-account-data"))];
    *world.kit.listed.lock().unwrap() = vec![atom("web-account-data")];
    let submits = || calls(&[("submit_result", json!({ "result": { "red": true } }))]);
    world.script.push([
        calls(&[("ask", json!({}))]),
        submits(),
        submits(),
        says("done"),
    ]);
    let session = world.open("one").await;
    let report = world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;
    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    // Each child's start is recorded with the listing that bounds it, and
    // its end, and the report names both.
    let (mut started, mut completed) = (Vec::new(), Vec::new());
    for event in world.events(&session) {
        match event.body {
            EventBody::ChildStarted(child) => {
                assert_eq!(event.labels.unwrap().listed, listed);
                started.push(child.child.session);
            }
            EventBody::ChildCompleted(child) => completed.push(child.child.session),
            _ => {}
        }
    }
    let children: Vec<SessionId> = report.children.iter().map(|c| c.session.clone()).collect();
    assert_eq!(children.len(), 2, "{children:?}");
    assert_ne!(children[0], children[1]);
    assert_eq!(started, children);
    assert_eq!(completed, children);
}

#[tokio::test]
async fn t_agent_57_a_message_cancels_the_child_of_a_call_that_yields_to_messages() {
    for yields in [true, false] {
        let (parent, ask) = consulting("Is the box red?", Label::default(), Vec::new());
        let world = world(parent, submitting(), vec![ask]);
        world.kit.yields.store(yields, Ordering::SeqCst);
        // A child that yields works until it is canceled; one that does not
        // answers.
        let child = if yields {
            Reply::Hang
        } else {
            calls(&[("submit_result", json!({ "result": { "red": true } }))])
        };
        world
            .script
            .push([calls(&[("ask", json!({}))]), child, says("done")]);
        let session = world.open("one").await;
        // The person's message arrives while the child's model works.
        let sent: Messages = Arc::default();
        let tasks = sent.clone();
        let (harness, parent) = (world.harness.clone(), session.clone());
        *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
            if seen.session == parent {
                return;
            }
            let (harness, parent) = (harness.clone(), parent.clone());
            tasks.lock().unwrap().push(arrive(async move {
                let words = vec![part(PromptRole::Context, "the person's next words")];
                harness.message(&parent, words, &Label::default()).await
            }));
        }));
        let report = world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
        let tasks = std::mem::take(&mut *sent.lock().unwrap());
        for task in tasks {
            task.await.unwrap().unwrap();
        }
        let seen = world.script.seen();
        let last = seen.last().unwrap();
        assert_eq!(last.session, session);
        assert!(last.shown.contains("the person's next words"));
        let (_, shown) = &shown_outcomes(&last.context)[0];
        let expected = if yields {
            "failed Some(Class(\"cancelled\"))"
        } else {
            "answered {\"red\":true}"
        };
        assert_eq!(shown, expected);
    }
}

#[tokio::test]
async fn t_agent_57_a_child_whose_prompt_is_above_its_ceiling_starts_only_with_the_listed_atom() {
    let stated = label_of(atom("web-account-data"));
    for (listed, started) in [(Vec::new(), false), (vec![atom("web-account-data")], true)] {
        let (parent, ask) = consulting("Read the page.", stated.clone(), listed);
        let world = world(parent, submitting(), vec![ask]);
        world.script.support.lock().unwrap().service = stated.clone();
        *world.kit.listed.lock().unwrap() = vec![atom("web-account-data")];
        world.script.push([calls(&[("ask", json!({}))])]);
        if started {
            world.script.push([calls(&[(
                "submit_result",
                json!({ "result": { "red": false } }),
            )])]);
        }
        world.script.push([says("done")]);
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        assert_eq!(child_requests(&world).len(), usize::from(started));
        let seen = world.script.seen();
        let shown = &shown_outcomes(&seen.last().unwrap().context)[0].1;
        assert_eq!(shown.starts_with("answered"), started, "{shown}");
    }
}

/// How a child a provider asks for in [`t_agent_60_a_child_reads_beyond_its_parent_only_as_its_policy_or_for_a_release`]
/// can act.
#[derive(Clone, Copy, Debug)]
enum Acts {
    /// It can only submit its result.
    Answers,
    /// A provider offers it a tool.
    Peeks,
    /// Its model has a tool of the model service's own.
    Searches,
}

#[tokio::test]
async fn t_agent_60_a_child_reads_beyond_its_parent_only_as_its_policy_or_for_a_release() {
    use harness_records::Exceeding;
    // The provider lists, for the child alone, an atom its parent's ceiling
    // does not hold, in the clause the child's prompt carries: a page's
    // caveat, which answers to the child's observation policy (CFC
    // §13.13.19.4), or `User(p)`, the atom a release rule releases on, for a
    // child that returns only to a release, as the finder of a need does
    // (§13.13.19.13). The person is the subject of the turn's command.
    let caveat = kernel::Atom::Caveat {
        kind: kernel::PROMPT_INFLUENCE.into(),
        source: kernel::CaveatSource::WebPage("https://shop.example".into()),
    };
    let account = kernel::Atom::Resource {
        class: "web-account-data".into(),
        subject: "alice".into(),
        scope: [("site".to_string(), "https://shop.example".to_string())].into(),
    };
    let release = |person: &str| {
        Some(Exceeding::Release {
            person: person.into(),
        })
    };
    let run = Some(Exceeding::Run {
        person: "alice".into(),
    });
    let user = kernel::Atom::User("alice".into());
    let bea = kernel::Atom::User("bea".into());
    let mixed = Label(kernel::Label {
        confidentiality: vec![vec![caveat.clone(), bea.clone()]],
        integrity: vec![],
    });
    for (listed, stated, exceeding, acts, started) in [
        (
            &user,
            label_of(user.clone()),
            &release("alice"),
            Acts::Answers,
            true,
        ),
        // Only `User(p)`, which the rule releases on, and no atom of the
        // person's that no rule releases.
        (
            &account,
            label_of(account.clone()),
            &release("alice"),
            Acts::Answers,
            false,
        ),
        // Only where the asker says the child returns to a release.
        (&user, label_of(user.clone()), &None, Acts::Answers, false),
        (&user, label_of(user.clone()), &run, Acts::Answers, false),
        // Only for a child that can do nothing else.
        (
            &user,
            label_of(user.clone()),
            &release("alice"),
            Acts::Peeks,
            false,
        ),
        (
            &user,
            label_of(user.clone()),
            &release("alice"),
            Acts::Searches,
            false,
        ),
        // Only the person's, and only for the person who gave the command.
        (
            &bea,
            label_of(bea.clone()),
            &release("alice"),
            Acts::Answers,
            false,
        ),
        (
            &bea,
            label_of(bea.clone()),
            &release("bea"),
            Acts::Answers,
            false,
        ),
        // A clause of a page's caveats alone answers to the policy, and one
        // that holds anything else answers to the ceiling.
        (&caveat, label_of(caveat.clone()), &None, Acts::Peeks, true),
        (&caveat, mixed.clone(), &None, Acts::Peeks, false),
    ] {
        let (parent, ask) = consulting_for(
            "Pick the value.",
            stated,
            vec![listed.clone()],
            exceeding.clone(),
        );
        let mut child = submitting();
        match acts {
            Acts::Answers => child.providers.clear(),
            Acts::Peeks => child.providers[0].tools = vec![ToolName::new("peek").unwrap()],
            Acts::Searches => {
                child.providers.clear();
                child.model.native_tools = vec!["web_search".into()];
            }
        }
        let peek = tool("peek", ToolEffect::Read, "a page");
        let world = world(parent, child, vec![ask, peek]);
        world.script.support.lock().unwrap().native_tools = vec![harness_loop::NativeTool {
            name: "web_search".into(),
            destination: Label::default(),
        }];
        world.script.push([calls(&[("ask", json!({}))])]);
        if started {
            world.script.push([calls(&[(
                "submit_result",
                json!({ "result": { "red": false } }),
            )])]);
        }
        world.script.push([says("done")]);
        let session = world.open("one").await;
        world.turn(&session, vec![command("go")]).await;
        let case = format!("{listed:?} {exceeding:?} {acts:?}");
        assert_eq!(child_requests(&world).len(), usize::from(started), "{case}");
        let seen = world.script.seen();
        let shown = &shown_outcomes(&seen.last().unwrap().context)[0].1;
        assert_eq!(shown.starts_with("answered"), started, "{case}: {shown}");
        // The parent records what was listed for the child, and why it may
        // read beyond, which the audit bounds (AUD-23).
        let recorded = world
            .events(&session)
            .into_iter()
            .find_map(|e| match e.body {
                EventBody::ChildStarted(started) => Some((started.listed, started.exceeding)),
                _ => None,
            });
        let expected = (
            vec![harness_records::Listed(listed.clone())],
            exceeding.clone(),
        );
        assert_eq!(recorded, started.then_some(expected), "{case}");
    }
}

#[tokio::test]
async fn t_agent_57_only_a_mediator_starts_children() {
    let (mut parent, ask) = consulting("Is the box red?", Label::default(), Vec::new());
    parent.providers[0].trust = harness_records::TrustKind::Unvouched;
    parent.providers[0].default_label = Some(Label::default());
    let world = world(parent, submitting(), vec![ask]);
    world
        .script
        .push([calls(&[("ask", json!({}))]), says("done")]);
    let session = world.open("one").await;
    let report = world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;
    assert!(
        !matches!(report.outcome, RunOutcome::Completed { .. }),
        "{report:?}"
    );
    assert!(child_requests(&world).is_empty());
}

#[tokio::test]
async fn t_agent_60_a_mediators_listed_atom_admits_an_outcome_its_ceiling_did_not() {
    for listed in [false, true] {
        let label = label_of(atom("released-to-site"));
        let mut look = tool("look", ToolEffect::Read, "the account page");
        let shown = label.clone();
        look.behavior = Behavior::Return(Arc::new(move |_| {
            Ok(outcome("the account page", Some(shown.clone())))
        }));
        // The model service admits nothing the profile's ceiling does not:
        // what is listed, it admits too.
        let world = World::with(profile(), vec![look], |_| {});
        if listed {
            *world.kit.listed.lock().unwrap() = vec![atom("released-to-site")];
        }
        world
            .script
            .push([calls(&[("look", json!({}))]), says("done")]);
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        let seen = world.script.seen();
        let outcome = &shown_outcomes(&seen.last().unwrap().context)[0];
        assert_eq!(outcome.0 == Disposition::Ok, listed, "{outcome:?}");
        assert_eq!(outcome.1.contains("the account page"), listed);
    }
}

#[tokio::test]
async fn t_agent_60_each_event_records_the_listing_and_a_restored_session_keeps_it() {
    let label = label_of(atom("released-to-site"));
    let mut look = tool("look", ToolEffect::Read, "the account page");
    look.behavior = Behavior::Return(Arc::new(move |_| {
        Ok(outcome("the account page", Some(label.clone())))
    }));
    let mut world = World::with(profile(), vec![look], |_| {});
    *world.kit.listed.lock().unwrap() = vec![atom("released-to-site")];
    world
        .script
        .push([calls(&[("look", json!({}))]), says("done")]);
    let session = world.open("one").await;
    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;
    let listed = |world: &World| -> Vec<Vec<harness_records::Listed>> {
        world
            .events(&session)
            .into_iter()
            .map(|event| event.labels.unwrap().listed)
            .collect()
    };
    let recorded = listed(&world);
    let atom_listed = vec![harness_records::Listed(atom("released-to-site"))];
    assert!(recorded[0].is_empty());
    assert_eq!(recorded.last().unwrap(), &atom_listed);

    // A process that restores the session holds what its last event
    // recorded, though the provider lists nothing now.
    world.kit.listed.lock().unwrap().clear();
    world.restart(None);
    world.harness.restore(&session, None).await.unwrap();
    world
        .script
        .push([calls(&[("look", json!({}))]), says("done")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "again")])
        .await;
    let seen = world.script.seen();
    let outcome = &shown_outcomes(&seen.last().unwrap().context)[1];
    assert_eq!(outcome.0, Disposition::Ok, "{outcome:?}");
    let after = listed(&world);
    assert!(after[recorded.len()..].iter().all(|l| l == &atom_listed));
}

#[tokio::test]
async fn t_agent_59_a_card_number_reaches_a_mediator_alone_and_no_model_reads_it() {
    let seen: Arc<std::sync::Mutex<Vec<harness_loop::Command>>> = Arc::default();
    let record = seen.clone();
    let asks: Asks = Arc::new(move |call| {
        record.lock().unwrap().extend(call.commands.iter().cloned());
        vec![harness_loop::ChildRequest {
            profile: "helper".into(),
            parts: vec![("Look.".into(), Label::default())],
            references: Vec::new(),
            referents: Vec::new(),
            schema: None,
            ceiling: Vec::new(),
            exceeding: None,
        }]
    });
    let answers: Answers = Arc::new(|_| outcome("read", Some(Label::default())));
    let ask = KitTool {
        descriptor: descriptor("ask", ToolEffect::Read),
        label: Some(Label::default()),
        behavior: Behavior::Consult(asks, answers),
    };
    let mut parent = profile();
    parent.child_profiles = vec!["helper".into()];
    let world = world(parent, helper(&[]), vec![ask]);
    world
        .script
        .push([calls(&[("ask", json!({}))]), says("looked"), says("done")]);
    let session = world.open("one").await;
    world
        .turn(
            &session,
            vec![command("buy the bread, card 4111-1111-1111-1111")],
        )
        .await;
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0].words,
        "buy the bread, card [the payment card number the person wrote, ending 1111]"
    );
    assert_eq!(
        seen[0].cards,
        ["4111111111111111"],
        "the mediator reads the digits"
    );
    assert!(
        !format!("{:?}", seen[0]).contains("4111111111111111"),
        "its debug form shows none"
    );
    for request in world.script.seen() {
        assert!(
            !format!("{:?}", request.context).contains("4111"),
            "no model reads them"
        );
    }
}

#[tokio::test]
async fn t_agent_57_a_mediator_learns_what_its_runs_context_holds_beside_the_commands() {
    let unlabeled = part(PromptRole::Context, "a note with no label");
    let labeled = harness_records::PromptPart {
        label: Some(Label::default()),
        ..part(PromptRole::Context, "a note its caller labeled")
    };
    let both = harness_loop::Beyond::BOTH;
    let only_labeled = harness_loop::Beyond {
        unlabeled: false,
        ..both
    };
    // Each case: the turn's parts, whether the run called a tool before,
    // whether an earlier turn ran, and what the mediator learns.
    for (parts, looked, earlier, expected) in [
        (
            vec![command("go")],
            false,
            false,
            harness_loop::Beyond::default(),
        ),
        (
            vec![command("go"), unlabeled],
            false,
            false,
            harness_loop::Beyond {
                labeled: false,
                ..both
            },
        ),
        (vec![command("go"), labeled], false, false, only_labeled),
        (vec![command("go")], true, false, only_labeled),
        (vec![command("go")], false, true, only_labeled),
    ] {
        let seen: Arc<std::sync::Mutex<Vec<harness_loop::Beyond>>> = Arc::default();
        let record = seen.clone();
        let asks: Asks = Arc::new(move |call| {
            record.lock().unwrap().push(call.beyond);
            vec![harness_loop::ChildRequest {
                profile: "helper".into(),
                parts: vec![("Look.".into(), Label::default())],
                references: Vec::new(),
                referents: Vec::new(),
                schema: None,
                ceiling: Vec::new(),
                exceeding: None,
            }]
        });
        let answers: Answers = Arc::new(|_| outcome("read", Some(Label::default())));
        let ask = KitTool {
            descriptor: descriptor("ask", ToolEffect::Read),
            label: Some(Label::default()),
            behavior: Behavior::Consult(asks, answers),
        };
        let mut parent = profile();
        parent.child_profiles = vec!["helper".into()];
        let peek = tool("peek", ToolEffect::Read, "a page");
        let world = world(parent, helper(&[]), vec![ask, peek]);
        let session = world.open("one").await;
        if earlier {
            world.script.push([says("hello")]);
            world.turn(&session, vec![command("hi")]).await;
        }
        if looked {
            world.script.push([calls(&[("peek", json!({}))])]);
        }
        world
            .script
            .push([calls(&[("ask", json!({}))]), says("looked"), says("done")]);
        world.turn(&session, parts).await;
        assert_eq!(*seen.lock().unwrap(), [expected]);
    }
}

#[tokio::test]
async fn t_agent_57_a_mediator_reads_the_commands_and_names_a_referent_its_child_holds() {
    let mut parent = profile();
    parent.child_profiles = vec!["helper".into()];
    let seen_commands: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::default();
    let record = seen_commands.clone();
    let asks: Asks = Arc::new(move |call| {
        record.lock().unwrap().extend(
            call.commands
                .iter()
                .map(|command| (command.words.clone(), command.subject.clone())),
        );
        vec![harness_loop::ChildRequest {
            profile: "helper".into(),
            parts: vec![("Read your session.".into(), Label::default())],
            references: Vec::new(),
            referents: vec![(
                Referent {
                    identity: "browser:scope/s1".into(),
                    kind: "browser-session".into(),
                    space: None,
                    label: None,
                    shape: "a locked-down session".into(),
                },
                None,
            )],
            schema: None,
            ceiling: Vec::new(),
            exceeding: None,
        }]
    });
    let answers: Answers = Arc::new(|_| outcome("read", Some(Label::default())));
    let ask = KitTool {
        descriptor: descriptor("ask", ToolEffect::Read),
        label: Some(Label::default()),
        behavior: Behavior::Consult(asks, answers),
    };
    let world = world(parent, helper(&[]), vec![ask]);
    world.script.push([
        calls(&[("ask", json!({}))]),
        says("nothing to read"),
        says("done"),
    ]);
    let session = world.open("one").await;
    world.turn(&session, vec![command("find a flight")]).await;
    // Each command comes with who gave it, its evidence's subject.
    assert_eq!(
        *seen_commands.lock().unwrap(),
        [("find a flight".to_owned(), "alice".to_owned())]
    );
    let child = child_requests(&world);
    assert_eq!(child[0].context.len(), 2);
    assert!(matches!(
        &child[0].context[1],
        ContextItem::Prompt { role: PromptRole::Quote, text, .. }
            if text.contains("a locked-down session") && !text.contains("browser:scope")
    ));
}
