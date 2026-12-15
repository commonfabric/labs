//! A turn: the steps of a run, the gate, the mediation of outcomes, the
//! loop's tools, limits, retries, and cancellation (module 26, "A turn" and
//! "The ceiling and the conversation's label").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::sync::Arc;

use harness_loop::{ContextItem, ModelResponse, Purpose, RequestedCall, TurnStart};
use harness_records::{
    Check, Class, Disposition, EffectClass, EnforcementMode, EventBody, EventKind, Label,
    LimitName, LoopTool, ProfileChoice, ProfileOwed, PromptRole, RunOutcome, RunStatus, Subject,
    ToolEffect, TrustKind, Usage, Verdict,
    usage::{CostEstimate, CostGap, CostTotal, EstimateTotal, Money, TokenCounts},
};
use serde_json::json;
use support::*;

#[tokio::test]
async fn agent_11_a_run_repeats_a_step_until_the_response_holds_no_call() {
    let world = World::new(
        profile(),
        vec![tool("look", ToolEffect::Read, "it is there")],
    );
    world.script.push([
        calls(&[("look", json!({}))]),
        calls(&[("look", json!({ "again": true }))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "look twice")])
        .await;

    assert_eq!(
        report.outcome,
        RunOutcome::Completed {
            result: None,
            message: Some("done".into())
        }
    );
    let seen = world.script.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].tools, ["look", "finish"]);
    // The third request holds the prompt, both messages, and both outcomes.
    assert_eq!(seen[2].context.len(), 5);
    assert_eq!(
        shown_outcomes(&seen[2].context),
        [
            (Disposition::Ok, "it is there".to_owned()),
            (Disposition::Ok, "it is there".to_owned())
        ]
    );
    assert_eq!(world.kit.invoked().len(), 2);
    let kinds: Vec<EventKind> = world
        .events(&session)
        .iter()
        .map(|event| event.body.kind())
        .collect();
    assert_eq!(
        kinds,
        [
            EventKind::SessionOpened,
            EventKind::TurnStarted,
            EventKind::ModelAttempt,
            EventKind::ModelMessage,
            EventKind::Decision,
            EventKind::ToolCallOutcome,
            EventKind::ModelAttempt,
            EventKind::ModelMessage,
            EventKind::Decision,
            EventKind::ToolCallOutcome,
            EventKind::ModelAttempt,
            EventKind::ModelMessage,
            EventKind::RunCompleted,
        ]
    );
}
