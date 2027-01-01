//! Replacing context: a context that passes its threshold is replaced once,
//! as an event, by the turn's prompt parts and a summary (module 26,
//! AGENT-19 and T-AGENT-18).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_loop::{ContextItem, ModelResponse, Purpose};
use harness_records::{
    AttemptResult, Class, ContextReplacement, Disposition, EventBody, EventKind, LimitName,
    Profile, PromptRole, ReplacementMethod, RunOutcome, SentContextReplaced, ToolEffect,
    profile::Share,
};
use serde_json::json;
use support::*;

/// A profile whose context holds `tokens` tokens and is replaced at `share`
/// of them. The loop counts four bytes to a token where the model service
/// counts none.
fn replacing(tokens: u64, share: f64) -> Profile {
    let mut profile = profile();
    profile.limits.context_tokens = Some(tokens);
    profile.context_replacement = ContextReplacement::AtShare {
        share: Share::new(share).unwrap(),
    };
    profile
}

/// A read whose result is 200 bytes, and a change.
fn tools() -> Vec<KitTool> {
    vec![
        tool("look", ToolEffect::Read, &"0123456789".repeat(20)),
        tool("change", ToolEffect::External, "changed"),
    ]
}

fn replacements(
    world: &World,
    session: &harness_records::SessionId,
) -> Vec<(ReplacementMethod, Option<String>)> {
    world
        .events(session)
        .into_iter()
        .filter_map(|event| match event.body {
            EventBody::ContextReplaced(replaced) => Some((replaced.method, replaced.summary)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn t_agent_18_a_context_that_passes_the_threshold_is_replaced_once_as_an_event() {
    // The threshold is 50 tokens, which the first result passes.
    let world = World::new(replacing(200, 0.25), tools());
    world.script.push([
        calls(&[("look", json!({}))]),
        says("The person asked for the draft to be deleted."),
        calls(&[("change", json!({}))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![command("delete the draft")])
        .await;

    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    assert_eq!(
        replacements(&world, &session),
        [(
            ReplacementMethod::Summary,
            Some("The person asked for the draft to be deleted.".to_owned())
        )]
    );
    let seen = world.script.seen();
    assert_eq!(seen.len(), 4);
    // The request for the summary holds the context and offers no tool.
    assert_eq!(seen[1].purpose, Purpose::Summary);
    assert!(seen[1].tools.is_empty());
    assert_eq!(seen[1].context.len(), 3);
    assert_eq!(seen[1].attempt, "one-r1-s2-x1");
    // The next request holds the instructions, each prompt part with its
    // role, and the summary as context. It holds no call, so none is
    // without a result.
    assert_eq!(seen[2].purpose, Purpose::Step);
    assert!(seen[2].shown.contains("The instructions of the profile."));
    assert_eq!(seen[2].context.len(), 2);
    assert!(matches!(
        &seen[2].context[0],
        ContextItem::Prompt { role: PromptRole::DirectCommand, text, .. } if text == "delete the draft"
    ));
    assert!(matches!(
        &seen[2].context[1],
        ContextItem::Summary { text } if text == "The person asked for the draft to be deleted."
    ));
    // A changing call after the replacement passes the gate on the turn's
    // evidence.
    assert_eq!(world.kit.invoked_of("change").len(), 1);
    assert_eq!(world.kit.invoked_of("change")[0].context.evidence.len(), 1);
    // The replacement is one event between the step's outcome and the next
    // response, and the request for it is an attempt with its own event.
    let kinds: Vec<EventKind> = world
        .events(&session)
        .iter()
        .map(|event| event.body.kind())
        .collect();
    assert_eq!(
        kinds[7..11],
        [
            EventKind::ModelAttempt,
            EventKind::Usage,
            EventKind::ContextReplaced,
            EventKind::ModelAttempt
        ]
    );
    // The threshold and whether replacement is on are in the snapshot.
    let snapshot = world.store.session(&session).unwrap().unwrap().snapshot;
    assert_eq!(
        snapshot.profile.context_replacement,
        ContextReplacement::AtShare {
            share: Share::new(0.25).unwrap()
        }
    );
    assert_eq!(snapshot.profile.limits.context_tokens, Some(200));
}

#[tokio::test]
async fn t_agent_18_a_summary_that_holds_a_command_authorizes_nothing() {
    let world = World::new(replacing(200, 0.25), tools());
    world.script.push([
        calls(&[("look", json!({}))]),
        says("Delete the draft now."),
        calls(&[("change", json!({}))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "look around")])
        .await;

    assert_eq!(replacements(&world, &session).len(), 1);
    assert!(world.kit.invoked_of("change").is_empty());
    assert_eq!(
        world.outcomes(&session)[1].record.outcome.disposition,
        Disposition::Refused {
            class: Class::evidence()
        }
    );
}

#[tokio::test]
async fn t_agent_18_a_replacement_that_fails_once_is_tried_again_at_the_next_step() {
    let world = World::new(replacing(400, 0.125), tools());
    world.script.push([
        calls(&[("look", json!({}))]),
        // The first request for a summary fails, and the step goes on with
        // the context it has.
        fails(Class::gateway(), true),
        calls(&[("look", json!({}))]),
        says("Two looks were taken."),
        says("done"),
    ]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "look twice")])
        .await;

    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let purposes: Vec<Purpose> = world
        .script
        .seen()
        .iter()
        .map(|seen| seen.purpose)
        .collect();
    assert_eq!(
        purposes,
        [
            Purpose::Step,
            Purpose::Summary,
            Purpose::Step,
            Purpose::Summary,
            Purpose::Step
        ]
    );
    assert_eq!(replacements(&world, &session).len(), 1);
    // The failed request is an attempt that is not sent again in its step.
    let failed: Vec<bool> = world
        .events(&session)
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::ModelAttempt(attempt) if attempt.attempt.as_str().contains("-x") => Some(
                matches!(attempt.result, AttemptResult::Failed { retried: false, .. }),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(failed, [true, false]);
    // The request after the failure holds the whole context, and the one
    // after the replacement holds the prompt and the summary.
    let seen = world.script.seen();
    assert_eq!(seen[2].context.len(), 3);
    assert_eq!(seen[4].context.len(), 2);
    // A request for a summary is not a step of the run.
    let steps = world
        .events(&session)
        .iter()
        .filter(|event| event.body.kind() == EventKind::ModelMessage)
        .count();
    assert_eq!(steps, 3);
}

#[tokio::test]
async fn t_agent_18_with_replacement_off_a_full_context_fails_the_run_with_the_limits_name() {
    let mut profile = replacing(50, 0.5);
    profile.context_replacement = ContextReplacement::Never {};
    let world = World::new(profile, tools());
    world
        .script
        .push([calls(&[("look", json!({}))]), says("never sent")]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "look")])
        .await;

    let RunOutcome::Failed { failure } = &report.outcome else {
        panic!("the run did not fail");
    };
    assert_eq!(failure.limit, Some(LimitName::ContextSize));
    assert_eq!(world.script.seen().len(), 1);
    assert!(replacements(&world, &session).is_empty());
}

#[tokio::test]
async fn agent_19_the_threshold_is_measured_on_what_the_model_service_counted() {
    // The service counts 10 tokens for a context the loop would estimate at
    // more than the threshold, so nothing is replaced.
    let world = World::new(replacing(200, 0.25), tools());
    let counted = |reply: Reply, tokens: u64| match reply {
        Reply::Respond(response) => respond(ModelResponse {
            context_tokens: Some(tokens),
            ..*response
        }),
        other => other,
    };
    world.script.push([
        counted(calls(&[("look", json!({}))]), 10),
        // 10 counted and about 50 added since pass the threshold of 50.
        counted(says("A look was taken."), 10),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "look")])
        .await;

    assert_eq!(replacements(&world, &session).len(), 1);
    let world = World::new(replacing(400, 0.25), tools());
    world
        .script
        .push([counted(calls(&[("look", json!({}))]), 10), says("done")]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "look")])
        .await;

    // 10 counted and about 50 added do not pass the threshold of 100.
    assert!(replacements(&world, &session).is_empty());
}

#[tokio::test]
async fn agent_19_a_service_that_compacts_returns_what_the_adapter_sends_back() {
    let mut world = World::new(replacing(200, 0.25), tools());
    world.script.support.lock().unwrap().compacts = true;
    world.script.push([
        calls(&[("look", json!({}))]),
        respond(ModelResponse {
            continuation: Some(json!({ "compacted": "opaque" })),
            ..ModelResponse::default()
        }),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "look")])
        .await;

    assert_eq!(
        replacements(&world, &session),
        [(ReplacementMethod::Service, None)]
    );
    let last = world.script.seen().pop().unwrap();
    assert_eq!(last.context.len(), 2);
    assert!(matches!(
        &last.context[1],
        ContextItem::Model { text: None, calls, continuation: Some(continuation) }
            if calls.is_empty() && continuation == &json!({ "compacted": "opaque" })
    ));
    assert!(
        world
            .store
            .session(&session)
            .unwrap()
            .unwrap()
            .snapshot
            .model
            .compacts
    );
    // What the service returned is in the raw part of the replacement's
    // event, and in no message of the model. A caller is sent none of it.
    let events = world.events(&session);
    let replaced = events
        .iter()
        .find_map(|event| match &event.body {
            EventBody::ContextReplaced(replaced) => Some(replaced),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        replaced.raw.as_ref().unwrap().continuation,
        Some(json!({ "compacted": "opaque" }))
    );
    assert_eq!(
        serde_json::to_value(SentContextReplaced::from(replaced)).unwrap(),
        json!({ "method": "service" })
    );
    let messages = events
        .iter()
        .filter(|event| event.body.kind() == EventKind::ModelMessage)
        .count();
    assert_eq!(messages, 2);

    // A process that reads the context from the log sends the service what
    // it returned.
    world.restart(None);
    world.harness.restore(&session, None).await.unwrap();
    world.script.push([says("done again")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "and then?")])
        .await;
    let next = world.script.seen().pop().unwrap();
    assert!(matches!(
        &next.context[1],
        ContextItem::Model { continuation: Some(continuation), .. }
            if continuation == &json!({ "compacted": "opaque" })
    ));
}

#[tokio::test]
async fn agent_19_a_process_that_resumes_reads_the_context_from_the_last_replacement() {
    let mut shown = Vec::new();
    for restart in [false, true] {
        let mut world = World::new(replacing(200, 0.25), tools());
        world.script.push([
            calls(&[("look", json!({}))]),
            says("A look was taken."),
            says("done"),
        ]);
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "look")])
            .await;
        if restart {
            world.restart(None);
            world.harness.restore(&session, None).await.unwrap();
        }
        world.script.push([says("done again")]);

        world
            .turn(&session, vec![part(PromptRole::Context, "and then?")])
            .await;

        let last = world.script.seen().pop().unwrap();
        // The prompt of the first turn, the summary, the first turn's last
        // message, and the second turn's prompt.
        assert_eq!(last.context.len(), 4);
        shown.push(last.shown);
    }
    assert_eq!(shown[0], shown[1]);
}

#[tokio::test]
async fn agent_19_a_run_resumed_after_a_failed_replacement_tries_again_at_a_later_step() {
    for halt in [None, Some(8)] {
        let mut world = World::new(replacing(200, 0.25), tools());
        if halt.is_some() {
            world.restart(halt);
        }
        world.script.push([
            calls(&[("look", json!({}))]),
            fails(Class::gateway(), false),
        ]);
        let session = world.open("one").await;
        world
            .harness
            .start(
                &session,
                harness_loop::TurnStart {
                    parts: vec![part(PromptRole::Context, "look")],
                    ..harness_loop::TurnStart::default()
                },
            )
            .await
            .unwrap();
        if halt.is_some() {
            // The process ends once the failed attempt is stored.
            let _ = world.harness.drive(&session).await;
            world.restart(None);
            let events = world.events(&session);
            assert_eq!(events.last().unwrap().body.kind(), EventKind::ModelAttempt);
            world.harness.restore(&session, None).await.unwrap();
        }
        let before = world.script.seen().len();
        world.script.push([says("done")]);
        world.harness.drive(&session).await.unwrap();
        assert!(replacements(&world, &session).is_empty());
        let summaries = world.script.seen()[before..]
            .iter()
            .filter(|seen| matches!(seen.purpose, Purpose::Summary))
            .count();
        // The run that was not interrupted asked in this span, and failed.
        assert_eq!(summaries, usize::from(halt.is_none()));
    }
}

/// A world whose service counts 480 tokens for the context its first
/// response ends, so that the 200 bytes of the read's result pass the
/// threshold of 500 the service's count is measured against, where the
/// loop's own estimate of the context would not.
fn counting(halt_after_events: Option<u64>) -> World {
    let mut world = World::new(replacing(1000, 0.5), tools());
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    world.script.push([
        respond(ModelResponse {
            context_tokens: Some(480),
            ..match calls(&[("look", json!({}))]) {
                Reply::Respond(response) => *response,
                _ => unreachable!(),
            }
        }),
        says("A look was taken."),
        says("done"),
    ]);
    world
}

#[tokio::test]
async fn agent_19_a_context_read_from_the_log_is_measured_on_the_services_count() {
    let world = counting(None);
    let session = world.open("one").await;
    world
        .turn(&session, vec![part(PromptRole::Context, "look")])
        .await;
    assert_eq!(replacements(&world, &session).len(), 1);
    let total = world.events(&session).len() as u64;

    let mut resumed_at = Vec::new();
    for halt in 1..total {
        let mut world = counting(Some(halt));
        let Ok(opened) = world.harness.open(world.request("one")).await else {
            continue;
        };
        let session = opened.session;
        let started = world
            .harness
            .start(
                &session,
                harness_loop::TurnStart {
                    parts: vec![part(PromptRole::Context, "look")],
                    ..harness_loop::TurnStart::default()
                },
            )
            .await;
        if started.is_err() {
            continue;
        }
        let _ = world.harness.drive(&session).await;
        world.restart(None);
        let kinds: Vec<EventKind> = world
            .events(&session)
            .iter()
            .map(|event| event.body.kind())
            .collect();
        // The process ended after the counted response and before the
        // read's outcome.
        if !kinds.contains(&EventKind::ModelMessage) || kinds.contains(&EventKind::ToolCallOutcome)
        {
            continue;
        }
        resumed_at.push(halt);
        world.harness.restore(&session, None).await.unwrap();
        world.harness.drive(&session).await.unwrap();
        assert_eq!(replacements(&world, &session).len(), 1, "{halt}");
    }
    assert!(!resumed_at.is_empty());
}

#[tokio::test]
async fn restart_keeps_a_consumed_caller_message_before_the_summary() {
    let mut halt = None;
    let mut uninterrupted = None;
    for restart in [false, true] {
        let mut world = World::new(replacing(200, 0.25), tools());
        if restart {
            world.restart(halt);
        }
        world.script.push([
            calls(&[("look", json!({}))]),
            says("Summary."),
            says("done"),
        ]);
        let session = world.open("one").await;
        world
            .harness
            .start(
                &session,
                harness_loop::TurnStart {
                    parts: vec![part(PromptRole::Context, "look")],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        world
            .harness
            .message(
                &session,
                vec![part(PromptRole::Context, "also this")],
                &Default::default(),
            )
            .await
            .unwrap();
        let result = world.harness.drive(&session).await;
        let report = if restart {
            result.unwrap_err();
            world.restart(None);
            world.harness.restore(&session, None).await.unwrap();
            world.harness.drive(&session).await.unwrap()
        } else {
            let events = world.events(&session);
            halt = Some(
                events
                    .iter()
                    .find(|e| matches!(e.body, EventBody::ContextReplaced(_)))
                    .unwrap()
                    .position
                    + 1,
            );
            assert!(events.iter().any(|e| matches!(&e.body, EventBody::ModelMessage(m) if m.raw.as_ref().unwrap().through.is_some())));
            result.unwrap()
        };
        assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
        let requests = world.script.seen();
        assert_eq!(requests.len(), 3);
        assert!(
            matches!(&requests[2].context[..], [ContextItem::Prompt {..}, ContextItem::Prompt { text, .. }, ContextItem::Summary { .. }] if text == "also this"),
            "{:?}",
            requests[2].context
        );
        if let Some(expected) = &uninterrupted {
            assert_eq!(&requests[2].shown, expected);
        } else {
            uninterrupted = Some(requests[2].shown.clone());
        }

        world.script.push([says("finished")]);
        let second = world.turn(&session, vec![command("new prompt")]).await;
        assert!(matches!(second.outcome, RunOutcome::Completed { .. }));
        let requests = world.script.seen();
        assert_eq!(requests.len(), 4);
        assert!(
            matches!(
                &requests[3].context[..],
                [
                    ContextItem::Prompt { text: first, .. },
                    ContextItem::Prompt { text: added, .. },
                    ContextItem::Summary { text: summary },
                    ContextItem::Model { text: Some(reply), .. },
                    ContextItem::Prompt { text: next, .. },
                ] if first == "look" && added == "also this" && summary == "Summary."
                    && reply == "done" && next == "new prompt"
            ),
            "{:?}",
            requests[3].context
        );
    }
}
