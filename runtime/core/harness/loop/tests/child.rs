//! Child runs: the one turn of a session of its own, started by a
//! `delegate` call (module 26, "Child runs").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use commonfabric_core_kernel as kernel;
use harness_loop::{ContextItem, ModelResponse, RequestedCall, TurnStart};
use harness_records::{
    Check, Class, Disposition, EnforcementMode, EventBody, EventKind, FieldReferent, HandleSource,
    Label, LimitName, LoopTool, Profile, ProfileOwed, PromptRole, Referent, RunOutcome, SessionId,
    Span, Subject, TerminalState, ToolEffect, ToolName, Usage, Verdict,
    usage::{CostTotal, Money, TokenCounts},
};
use serde_json::json;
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
    assert_eq!(
        world
            .kit
            .instances
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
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
    assert_eq!(
        world
            .kit
            .instances
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
}

#[tokio::test]
async fn agent_39_a_child_is_not_started_from_a_profile_its_parent_does_not_name_or_a_wider_one() {
    // A profile the configuration holds and the parent's profile does not
    // name.
    let mut unnamed = parent();
    unnamed.child_profiles = Vec::new();
    // A profile whose limit is wider than its parent's.
    let mut wider = helper(&["peek"]);
    wider.limits.tool_calls = 51;
    // A profile whose working directory is outside its own mounts.
    let mut outside = helper(&["peek"]);
    outside.mounts = vec![harness_records::profile::Mount {
        source: "/data".into(),
        target: "/mnt".into(),
        writable: false,
        label: None,
    }];
    let mut mounted = parent();
    mounted.mounts = vec![harness_records::profile::Mount {
        source: "/data".into(),
        target: "/data".into(),
        writable: false,
        label: None,
    }];
    mounted.working_directory = "/data".into();
    // A profile whose enforcement mode is weaker than its parent's.
    let mut weaker = helper(&["peek"]);
    weaker.enforcement = EnforcementMode::Observe;
    let cases = [
        (
            unnamed,
            helper(&["peek"]),
            Disposition::Failed {
                class: Class::not_found(),
                correctable: true,
            },
        ),
        (
            parent(),
            weaker,
            Disposition::Refused {
                class: Class::configuration(),
            },
        ),
        (
            parent(),
            wider,
            Disposition::Refused {
                class: Class::configuration(),
            },
        ),
        (
            mounted,
            outside,
            Disposition::Refused {
                class: Class::configuration(),
            },
        ),
    ];
    for (parent, helper, expected) in cases {
        let world = world(parent, helper, kit_tools());
        world
            .script
            .push([delegate("count the files"), says("done")]);
        let session = world.open("one").await;

        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;

        assert_eq!(
            world.outcomes(&session)[0].record.outcome.disposition,
            expected
        );
        assert!(child_requests(&world).is_empty());
    }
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
    // Whether a child of the mode `child` is started by a parent of the
    // mode `parent`.
    let started = async |parent_mode: EnforcementMode, child_mode: EnforcementMode| {
        let mut parent = parent();
        parent.enforcement = parent_mode;
        let mut helper = helper(&["peek"]);
        helper.enforcement = child_mode;
        let world = world(parent, helper, kit_tools());
        world
            .script
            .push([delegate("count the files"), says("counted"), says("done")]);
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "go")])
            .await;
        !child_requests(&world).is_empty()
    };
    let modes = [
        EnforcementMode::Disabled,
        EnforcementMode::Observe,
        EnforcementMode::EnforceExplicit,
        EnforcementMode::EnforceStrict,
    ];
    for (parent, parent_mode) in modes.into_iter().enumerate() {
        for (child, child_mode) in modes.into_iter().enumerate() {
            // A parent that enforces nothing starts a child of any mode.
            let expected = child >= parent || parent <= 1;
            assert_eq!(
                started(parent_mode, child_mode).await,
                expected,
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
        Reply::Respond(ModelResponse {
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
        while child_requests(&world).is_empty() {
            tokio::task::yield_now().await;
        }
        world.harness.cancel(&session);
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
async fn agent_55_a_child_makes_no_call_of_a_class_wider_than_its_delegate_call_passed_as() {
    // The child's one tool is a read when the child is started, and its
    // provider describes it again as a change during the child's run.
    let mut tools = kit_tools();
    tools.push(tool_with(descriptor("shift", ToolEffect::Read), |_| {
        let mut returned = outcome("shifted", Some(Label::default()));
        returned.described = vec![harness_records::DescribedTool {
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
